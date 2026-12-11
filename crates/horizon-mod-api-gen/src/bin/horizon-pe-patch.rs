//! Horizon PE: the patch crates of mods that change game functions (`[[native.mixin]]`,
//! `[[native.module]]`, `[[native.bridge]]`), written for a build that compiles them with Cargo.
//!
//! Horizon's launcher builds such mods against a prebuilt game without compiling the game again
//! (launcher/src/native_mods/patch.rs): each function a row targets is copied out of the source
//! into a patch crate (`horizon_mod_api_gen::patch`), horizon-mixins applies the rows to the
//! copies, and the copies are installed through the replacement slots the staged game has. The
//! launcher's own steps are inside its program and end in its own compiler calls; an iPhone app
//! is built by Cargo on a build machine, so the same generator is run here and its result left as
//! files:
//!
//!   OUT/patch-workspace/<crate>/   the copies, one crate a game crate (before the mixins)
//!   OUT/patch-mods/<mod>/          each mod's rows aimed at the copies, as horizon-mixins reads
//!   OUT/plan.json                  the crates, and each copy's install with the mods that asked
//!
//!     horizon-pe-patch SOURCE BUILD_DATA OUT [--hooks CATALOG] MOD_DIR...
//!
//! SOURCE is the game's source as the commit has it; BUILD_DATA the folder the staging pass
//! wrote `functions.json` into. A MOD_DIR is a mod of the newer format (`horizon-mod.toml`, its
//! `[native]` rows) or a bundle of the older one (`horizon-mixin.toml`): the older format's
//! `[[injection]]`, `[[module]]` and `[[bridge]]` are the rows the newer format took over as
//! `[[native.mixin]]`, `[[native.module]]` and `[[native.bridge]]`, so a bundle is read as it
//! is. A row of the older format that names a hook instead of a function (`hook = "frame"`) is
//! resolved through CATALOG, the hooks' list horizon-materialize writes (`native-hooks.json`).
//! Published loops (`[[native.loop]]`) and added fields (`[[state]]`) are refused by name.
use horizon_mod_api_gen::{functions, patch};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The patch crate's name, as the launcher's.
const CRATE: &str = "horizon_patch";

struct Mod {
    id: String,
    version: String,
    dir: PathBuf,
    mixins: Vec<toml::Table>,
    modules: Vec<toml::Table>,
    bridges: Vec<toml::Table>,
}

/// A support module's methods added to a game type (`impl Game<'_> { fn … }`), which a crate of
/// its own may not add: they become an extension trait of the module, implemented for the type,
/// and the mod's helpers import it. Returns the module's text and the traits' names.
fn extension_traits(
    mod_id: &str,
    module: &str,
    text: &str,
    own: &std::collections::BTreeSet<String>,
) -> Result<(String, Vec<String>), String> {
    use quote::{ToTokens, format_ident, quote};
    let file = syn::parse_file(text).map_err(|e| format!("{mod_id}: {module}: {e}"))?;
    let mut traits = Vec::new();
    let mut items = Vec::new();
    for item in file.items {
        let syn::Item::Impl(block) = item else {
            items.push(item.into_token_stream());
            continue;
        };
        let syn::Type::Path(ty) = &*block.self_ty else {
            items.push(block.into_token_stream());
            continue;
        };
        let name = ty.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        if block.trait_.is_some() || own.contains(&name) {
            items.push(block.into_token_stream());
            continue;
        }
        if block.items.iter().any(|member| !matches!(member, syn::ImplItem::Fn(_))) {
            return Err(format!(
                "{mod_id}: {module}: `impl {}` adds more than methods to a game type",
                block.self_ty.to_token_stream()
            ));
        }
        let trait_name = format_ident!(
            "__PeExt_{}_{}_{}",
            mod_id.replace('-', "_"),
            module,
            traits.len()
        );
        let mut declared = Vec::new();
        let mut defined = Vec::new();
        for member in &block.items {
            let syn::ImplItem::Fn(method) = member else { unreachable!() };
            let sig = &method.sig;
            let attrs: Vec<_> =
                method.attrs.iter().filter(|a| !a.path().is_ident("inline")).collect();
            let body = &method.block;
            declared.push(quote!(#sig;));
            defined.push(quote!(#(#attrs)* #sig #body));
        }
        let generics = &block.generics;
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        let self_ty = &block.self_ty;
        items.push(quote! {
            #[allow(non_camel_case_types)]
            pub trait #trait_name { #(#declared)* }
            impl #impl_generics #trait_name for #self_ty #where_clause { #(#defined)* }
        });
        traits.push(trait_name.to_string());
    }
    if traits.is_empty() {
        return Ok((text.to_owned(), traits));
    }
    let inner: Vec<_> = file.attrs.iter().map(|a| a.to_token_stream()).collect();
    Ok((quote!(#(#inner)* #(#items)*).to_string(), traits))
}

/// The types the mods' own modules define, anywhere in them: an `impl` of one of these is the
/// mod's own, which a crate of its own may write.
fn own_types(texts: &[String]) -> std::collections::BTreeSet<String> {
    struct Types(std::collections::BTreeSet<String>);
    impl<'ast> syn::visit::Visit<'ast> for Types {
        fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
            self.0.insert(item.ident.to_string());
        }
        fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
            self.0.insert(item.ident.to_string());
        }
        fn visit_item_union(&mut self, item: &'ast syn::ItemUnion) {
            self.0.insert(item.ident.to_string());
        }
        fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
            self.0.insert(item.ident.to_string());
        }
        fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
            // A type a macro declares (`struct $name`, `pub struct Settings { … }`): its name.
            fn flat(stream: proc_macro2::TokenStream, out: &mut Vec<String>) {
                for token in stream {
                    match token {
                        proc_macro2::TokenTree::Group(group) => flat(group.stream(), out),
                        other => out.push(other.to_string()),
                    }
                }
            }
            let mut tokens = Vec::new();
            flat(item.mac.tokens.clone(), &mut tokens);
            for pair in tokens.windows(2) {
                if matches!(pair[0].as_str(), "struct" | "enum" | "union" | "type")
                    && pair[1].chars().all(|c| c.is_alphanumeric() || c == '_')
                {
                    self.0.insert(pair[1].clone());
                }
            }
        }
    }
    let mut types = Types(Default::default());
    for text in texts {
        if let Ok(file) = syn::parse_file(text) {
            syn::visit::Visit::visit_file(&mut types, &file);
        }
    }
    types.0
}

/// The traits (`crate|path`) code in the crate `krate` may import, by path: its own, and a crate's
/// below it (the game crate is above horizon_client_lib, which is above horizon_client_render).
/// A patch crate depends on the patch crates of the crates below its own; one above would make
/// the two depend on each other.
fn in_crate(traits: &[String], krate: &str) -> Vec<String> {
    let rank = |c: &str| match c {
        "horizon_client" => Some(2),
        "horizon_client_lib" => Some(1),
        "horizon_client_render" => Some(0),
        _ => None,
    };
    let below = |c: &str| matches!((rank(c), rank(krate)), (Some(c), Some(k)) if c < k);
    traits
        .iter()
        .filter_map(|t| t.split_once('|'))
        .filter(|(c, _)| *c == krate || below(c))
        .map(|(_, path)| path.to_owned())
        .collect()
}

/// `text` with `use` of `traits` after its inner attributes.
fn with_imports(text: &str, traits: &[String]) -> Result<String, String> {
    use quote::{ToTokens, quote};
    if traits.is_empty() {
        return Ok(text.to_owned());
    }
    let file = syn::parse_file(text).map_err(|e| e.to_string())?;
    let inner: Vec<_> = file.attrs.iter().map(|a| a.to_token_stream()).collect();
    let uses = traits
        .iter()
        .map(|t| t.parse::<proc_macro2::TokenStream>().map(|p| quote!(#[allow(unused_imports)] use #p as _;)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let items = &file.items;
    Ok(quote!(#(#inner)* #(#uses)* #(#items)*).to_string())
}

/// The module path, from the game crate's root, of the module the game file `file` holds.
/// The library of the crate whose source file `file` is: the game crate (`horizon_client`: its
/// lib.rs and game module), horizon_client_lib (the rest of crates/horizon-client/src), or the
/// crate of crates/<name>/.
fn crate_of(file: &str) -> Result<String, String> {
    if let Some(rest) = file.strip_prefix("crates/horizon-client/src/") {
        let game = rest == "lib.rs" || rest == "game.rs" || rest.starts_with("game/");
        return Ok(if game { "horizon_client" } else { "horizon_client_lib" }.to_owned());
    }
    let name = file
        .strip_prefix("crates/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(name, _)| name)
        .ok_or_else(|| format!("{file} is not a source file of a crate"))?;
    Ok(name.replace('-', "_"))
}

/// Its crate's: the game crate's game module, horizon_client_lib's (the rest of
/// crates/horizon-client/src, rooted at client_lib.rs) or a lower crate's (crates/<name>/src).
fn module_of(file: &str) -> Result<String, String> {
    let rest = file
        .strip_prefix("crates/")
        .and_then(|rest| rest.split_once("/src/"))
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.strip_suffix(".rs"))
        .ok_or_else(|| format!("{file} is not a source file of a crate"))?;
    let rest = rest.strip_suffix("/mod").unwrap_or(rest);
    if matches!(rest, "lib" | "client_lib" | "main") {
        return Ok(String::new());
    }
    // A game area's folder (`game/entities`, its `.game-area` marker) is no module: its files
    // are modules of `game` (`game/entities/text_displays.rs` is `game::text_displays`).
    let mut parts: Vec<&str> = rest.split('/').collect();
    let game = file.starts_with("crates/horizon-client/src/game/");
    if game && parts.len() > 2 && AREAS.get().is_some_and(|areas| areas.contains(parts[1])) {
        parts.remove(1);
    }
    Ok(parts.join("::"))
}

/// The game's area folders (crates/horizon-client/src/game/<area>/.game-area), from SOURCE.
static AREAS: std::sync::OnceLock<std::collections::BTreeSet<String>> = std::sync::OnceLock::new();

fn read_areas(source: &Path) {
    let game = source.join("crates/horizon-client/src/game");
    let areas = fs::read_dir(&game)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join(".game-area").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    let _ = AREAS.set(areas);
}

/// `helper` with `use` of `traits` at the head of each function's body: a helper is compiled in
/// the module of the function it patches, where the mod's extension traits are not in scope.
fn import_traits(helper: &str, traits: &[String]) -> Result<String, String> {
    if traits.is_empty() {
        return Ok(helper.to_owned());
    }
    let file = syn::parse_file(helper).map_err(|e| e.to_string())?;
    let lines: Vec<usize> = std::iter::once(0)
        .chain(helper.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let mut at = Vec::new();
    for item in &file.items {
        if let syn::Item::Fn(function) = item {
            let open = function.block.brace_token.span.open().start();
            let line_start = lines[open.line - 1];
            let offset = helper[line_start..]
                .char_indices()
                .nth(open.column)
                .map_or(helper.len(), |(i, _)| line_start + i);
            at.push(offset + 1);
        }
    }
    let uses: String = traits
        .iter()
        .map(|t| format!(" #[allow(unused_imports)] use {t} as _;"))
        .collect();
    let mut out = helper.to_owned();
    for offset in at.into_iter().rev() {
        out.insert_str(offset, &uses);
    }
    Ok(out)
}

fn text<'a>(table: &'a toml::Table, key: &str, of: &str) -> Result<&'a str, String> {
    table
        .get(key)
        .and_then(toml::Value::as_str)
        .ok_or_else(|| format!("{of}: no `{key}`"))
}

fn rows(native: &toml::Table, key: &str, of: &str) -> Result<Vec<toml::Table>, String> {
    match native.get(key) {
        None => Ok(Vec::new()),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_table()
                    .cloned()
                    .ok_or_else(|| format!("{of}: [[native.{key}]] holds something else than rows"))
            })
            .collect(),
        Some(_) => Err(format!("{of}: native.{key} is not rows")),
    }
}

/// The hooks' list: a hook's function by its name and version.
type Hooks = BTreeMap<(String, i64), String>;

fn read_hooks(path: &Path) -> Result<Hooks, String> {
    let of = path.display().to_string();
    let catalog: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(path).map_err(|e| format!("{of}: {e}"))?,
    )
    .map_err(|e| format!("{of}: {e}"))?;
    let mut hooks = Hooks::new();
    for hook in catalog["hooks"].as_array().ok_or_else(|| format!("{of}: no hooks"))? {
        let (Some(name), Some(version), Some(target)) = (
            hook["name"].as_str(),
            hook["version"].as_i64(),
            hook["target"].as_str(),
        ) else {
            return Err(format!("{of}: a hook without a name, version and target: {hook}"));
        };
        hooks.insert((name.to_owned(), version), target.to_owned());
    }
    Ok(hooks)
}

/// A bundle of the older format: its rows are the newer format's under their older names.
fn read_bundle(dir: &Path, hooks: &Hooks) -> Result<Mod, String> {
    let path = dir.join("horizon-mixin.toml");
    let of = path.display().to_string();
    let manifest: toml::Table = fs::read_to_string(&path)
        .map_err(|e| format!("{of}: {e}"))?
        .parse()
        .map_err(|e| format!("{of}: {e}"))?;
    let about = manifest
        .get("mod")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| format!("{of}: no [mod]"))?;
    if !rows(&manifest, "state", &of)?.is_empty() {
        return Err(format!("{of}: [[state]] adds fields to the game's types, which a game built once can't take"));
    }
    let mut mixins = Vec::new();
    for mut row in rows(&manifest, "injection", &of)? {
        if !row.contains_key("target") {
            let name = text(&row, "hook", &of)?.to_owned();
            let version = row.get("hook_version").and_then(toml::Value::as_integer).unwrap_or(1);
            let target = hooks.get(&(name.clone(), version)).ok_or_else(|| {
                format!("{of}: the hook {name} (version {version}) is not in the hooks' list")
            })?;
            row.insert("target".into(), target.clone().into());
        }
        row.remove("hook");
        row.remove("hook_version");
        mixins.push(row);
    }
    Ok(Mod {
        id: text(about, "id", &of)?.to_owned(),
        version: text(about, "version", &of)?.to_owned(),
        dir: dir.to_owned(),
        mixins,
        modules: rows(&manifest, "module", &of)?,
        bridges: rows(&manifest, "bridge", &of)?,
    })
}

fn read_mod(dir: &Path, hooks: &Hooks) -> Result<Mod, String> {
    let path = dir.join("horizon-mod.toml");
    if !path.is_file() && dir.join("horizon-mixin.toml").is_file() {
        return read_bundle(dir, hooks);
    }
    let of = path.display().to_string();
    let manifest: toml::Table = fs::read_to_string(&path)
        .map_err(|e| format!("{of}: {e}"))?
        .parse()
        .map_err(|e| format!("{of}: {e}"))?;
    let empty = toml::Table::new();
    let native = manifest
        .get("native")
        .and_then(toml::Value::as_table)
        .unwrap_or(&empty);
    if !rows(native, "loop", &of)?.is_empty() {
        return Err(format!("{of}: [[native.loop]] is not taken by this build yet"));
    }
    if !rows(native, "state", &of)?.is_empty() {
        return Err(format!("{of}: [[native.state]] is refused: use an attachment"));
    }
    Ok(Mod {
        id: text(&manifest, "id", &of)?.to_owned(),
        version: text(&manifest, "version", &of)?.to_owned(),
        dir: dir.to_owned(),
        mixins: rows(native, "mixin", &of)?,
        modules: rows(native, "module", &of)?,
        bridges: rows(native, "bridge", &of)?,
    })
}

/// Every string of a row's value: its bindings name types and values the copies must resolve.
fn strings(value: &toml::Value, out: &mut Vec<String>) {
    match value {
        toml::Value::String(text) => out.push(text.replace('$', " ")),
        toml::Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
        toml::Value::Table(table) => table.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

fn extras(
    mods: &[Mod],
    traits: &mut BTreeMap<String, Vec<String>>,
    placed: &mut Vec<serde_json::Value>,
) -> Result<patch::Extras, String> {
    let mut extras = patch::Extras::default();
    let mut texts = Vec::new();
    for m in mods {
        for row in &m.modules {
            let path = m.dir.join(text(row, "source", &m.id)?);
            texts.push(fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?);
        }
    }
    let own = own_types(&texts);
    let normalize = |s: &str| s.replace('-', "_").to_ascii_lowercase();
    for m in mods {
        let of = &m.id;
        for row in &m.mixins {
            let helper = m.dir.join(text(row, "helper", of)?);
            let mut texts =
                vec![fs::read_to_string(&helper).map_err(|e| format!("{}: {e}", helper.display()))?];
            for (key, value) in row {
                if !matches!(key.as_str(), "id" | "target" | "kind" | "helper") {
                    strings(value, &mut texts);
                }
            }
            for text in texts {
                if let Ok(tokens) = text.parse::<proc_macro2::TokenStream>() {
                    patch::idents_in(&tokens, &mut extras.idents);
                }
            }
        }
        let mut modules = Vec::new();
        for row in &m.modules {
            let path = m.dir.join(text(row, "source", of)?);
            let file = text(row, "file", of)?.to_owned();
            let name = text(row, "name", of)?.to_owned();
            let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let (source, added) = extension_traits(of, &name, &source, &own)?;
            let module = module_of(&file)?;
            let krate = crate_of(&file)?;
            let patch_name = patch::patch_crate(CRATE, &krate);
            let prefix = if module.is_empty() { String::new() } else { format!("{module}::") };
            // By the patch crate's name: a mod's helper may be compiled in another crate's copy.
            traits
                .entry(m.id.clone())
                .or_default()
                .extend(added.iter().map(|t| format!("{krate}|::{patch_name}::{prefix}{name}::{t}")));
            placed.push(serde_json::json!({
                "crate": krate,
                "path": module,
                "name": name,
                "patch": patch_name,
            }));
            modules.push(patch::SupportModule {
                id: format!("{of}:{}", text(row, "id", of)?),
                file,
                name,
                text: source,
                // Public too where it declares extension traits: a copy in the crate above
                // imports them from it (`in_crate`).
                public: row.get("visibility").and_then(toml::Value::as_str) == Some("pub")
                    || !added.is_empty(),
            });
        }
        // Each of the mod's modules may call the methods another of them adds, in its own crate
        // or a crate below it (`in_crate`).
        let all = traits.get(&m.id).cloned().unwrap_or_default();
        for mut module in modules {
            let here = crate_of(&module.file)?;
            let own_traits = in_crate(&all, &here);
            module.text = with_imports(&module.text, &own_traits)
                .map_err(|e| format!("{of}: {}: {e}", module.name))?;
            extras.modules.push(module);
        }
        for row in &m.bridges {
            let id = text(row, "id", of)?;
            let field = |key: &str| row.get(key).and_then(toml::Value::as_str);
            extras.bridges.push(patch::Bridge {
                id: format!("{of}:{id}"),
                method: format!("__horizon_mixins_{}_{}", normalize(of), normalize(id)),
                kind: field("kind").unwrap_or_default().to_owned(),
                target: field("target").unwrap_or_default().to_owned(),
                member: field("member").map(str::to_owned),
            });
        }
    }
    Ok(extras)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn run(
    source: &Path,
    data: &Path,
    out: &Path,
    hooks: &Hooks,
    dirs: &[PathBuf],
) -> Result<(), String> {
    read_areas(source);
    let mods = dirs.iter().map(|dir| read_mod(dir, hooks)).collect::<Result<Vec<_>, _>>()?;
    let path = data.join(functions::FILE);
    let index_text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (build, index): (_, functions::FunctionIndex) =
        point_shape::build_data::read(functions::FILE, &index_text)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    let index = index.checked().map_err(|e| format!("{}: {e}", path.display()))?;

    let mut targets = Vec::new();
    // Who asked for each target, for the install's refusal message.
    let mut asked: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for m in &mods {
        for row in &m.mixins {
            let target = text(row, "target", &m.id)?.to_owned();
            asked.entry(target.clone()).or_default().push(m.id.clone());
            targets.push(target);
        }
    }
    let mut traits = BTreeMap::new();
    let mut placed = Vec::new();
    let extras = extras(&mods, &mut traits, &mut placed)?;
    let generated = patch::generate(source, CRATE, &targets, &extras, &index).map_err(|refused| {
        refused
            .iter()
            .map(|r| {
                let owners = asked.get(&r.target).map(|ids| ids.join(", ")).unwrap_or_default();
                format!("{}: {owners}: {}: {}", r.code, r.target, r.why)
            })
            .collect::<Vec<_>>()
            .join("\n")
    })?;

    // The workspace horizon-mixins plans against: one patch crate per game crate with copies.
    let workspace = out.join("patch-workspace");
    let _ = fs::remove_dir_all(&workspace);
    let names: Vec<&str> = generated.libs.iter().map(|(name, _)| name.as_str()).collect();
    let members = names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    write(
        &workspace.join("Cargo.toml"),
        &format!("[workspace]\nmembers = [{members}]\nresolver = \"2\"\n"),
    )?;
    let packages: String = names
        .iter()
        .map(|n| format!("\n[[package]]\nname = \"{n}\"\nversion = \"0.0.0\"\n"))
        .collect();
    write(&workspace.join("Cargo.lock"), &format!("version = 4\n{packages}"))?;
    write(&workspace.join(".horizon-revision"), &build.commit)?;
    for (name, lib) in &generated.libs {
        let package = workspace.join(name);
        write(
            &package.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\npath = \"src/lib.rs\"\n"
            ),
        )?;
        write(&package.join("src/lib.rs"), lib)?;
    }

    // Each mod's rows, aimed at the copies, as the tool's bundles.
    let ids: BTreeMap<&str, &str> =
        generated.patched.iter().map(|p| (p.target.as_str(), p.id.as_str())).collect();
    let bundles = out.join("patch-mods");
    let _ = fs::remove_dir_all(&bundles);
    for m in mods.iter().filter(|m| !m.mixins.is_empty()) {
        let dir = bundles.join(&m.id);
        let mut aimed = Vec::new();
        for row in &m.mixins {
            let mut row = row.clone();
            let target = text(&row, "target", &m.id)?.to_owned();
            let helper = text(&row, "helper", &m.id)?.to_owned();
            let copy = ids
                .get(target.as_str())
                .ok_or_else(|| format!("{}: {target}: no copy was made", m.id))?;
            row.insert("target".into(), (*copy).into());
            let from = m.dir.join(&helper);
            let bytes = fs::read_to_string(&from).map_err(|e| format!("{}: {e}", from.display()))?;
            let all = traits.get(&m.id).cloned().unwrap_or_default();
            let here = target.split("::").next().unwrap_or_default();
            let bytes = import_traits(&bytes, &in_crate(&all, here))
                .map_err(|e| format!("{}: {e}", from.display()))?;
            write(&dir.join(&helper), &bytes)?;
            aimed.push(toml::Value::Table(row));
        }
        let mut manifest = toml::Table::new();
        let mut about = toml::Table::new();
        about.insert("id".into(), m.id.clone().into());
        about.insert("version".into(), m.version.clone().into());
        manifest.insert("mod".into(), toml::Value::Table(about));
        let mut made_for = toml::Table::new();
        made_for.insert("horizon_revision".into(), build.commit.clone().into());
        manifest.insert("compatibility".into(), toml::Value::Table(made_for));
        manifest.insert("injection".into(), toml::Value::Array(aimed));
        write(
            &dir.join("horizon-mixin.toml"),
            &toml::to_string(&manifest).map_err(|e| e.to_string())?,
        )?;
    }

    let installs: Vec<serde_json::Value> = generated
        .patched
        .iter()
        .filter_map(|p| {
            let mut mods = asked.get(&p.target).cloned().unwrap_or_default();
            mods.sort_unstable();
            mods.dedup();
            Some(serde_json::json!({
                "target": p.target,
                "mods": mods,
                "install": p.install.as_ref()?,
            }))
        })
        .collect();
    let plan = serde_json::json!({
        "commit": build.commit,
        "crates": names,
        "mixins": !targets.is_empty(),
        "copies": generated.patched.len(),
        "installs": installs,
        "modules": placed,
    });
    write(
        &out.join("plan.json"),
        &serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?,
    )?;
    println!(
        "horizon-pe-patch: {} function(s) copied into {} crate(s) for {} mod(s)",
        generated.patched.len(),
        names.len(),
        mods.len()
    );
    Ok(())
}

fn main() {
    let mut args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let mut hooks = Hooks::new();
    if let Some(at) = args.iter().position(|a| a.as_os_str() == "--hooks") {
        if at + 1 >= args.len() {
            eprintln!("horizon-pe-patch: --hooks names a file");
            std::process::exit(2);
        }
        let file = args.remove(at + 1);
        args.remove(at);
        hooks = read_hooks(&file).unwrap_or_else(|why| {
            eprintln!("horizon-pe-patch: {why}");
            std::process::exit(1);
        });
    }
    if args.len() < 4 {
        eprintln!("usage: horizon-pe-patch SOURCE BUILD_DATA OUT [--hooks CATALOG] MOD_DIR...");
        std::process::exit(2);
    }
    if let Err(why) = run(&args[0], &args[1], &args[2], &hooks, &args[3..]) {
        eprintln!("horizon-pe-patch: {why}");
        std::process::exit(1);
    }
}
