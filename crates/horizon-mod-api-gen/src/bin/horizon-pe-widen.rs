//! Horizon PE: every item a module declares `pub`, in the given source folders of a copy of the
//! source kept for older-format mods (tools/older_mod_base.py).
//!
//! A mod's patched functions are compiled in crates of their own, which mirror the game's modules
//! (`horizon_mod_api_gen::patch`) and so name the game's items from outside the crate. Horizon's
//! staging pass makes reachable what its list names, in the game crate; the older mods name more,
//! and in the crates below it too.
//!
//! Only what can't change what the game does: a module's own items (functions, types,
//! constants, statics, traits, modules, its `use`s). Never a method or a field: one made visible
//! where it was not can take a call or a field access another resolved to before (a trait's
//! method, a field behind a `Deref`), and the game would do something else. Nor an item named as
//! a prelude name or a crate (SKIP, one name a line): made visible to a module that glob-imports
//! its module, it would stand in front of the prelude's or the crate's. Nor what a `use` brings
//! in by such a name or a `macro_rules!` macro's (a macro not exported can't be made public by a
//! `use`), nor a glob (`pub use super::*` would re-export every name of the module above, a
//! module of the same name as a function beside it too), nor a name a `use` brings in that a
//! module beside it is named (`mod event_loop` and `use loading_screen::event_loop`: the patch
//! crates re-export the module by its path, which would bring the function too, and their copy
//! of the `use` brings it again): a `use` that brings in some of those and
//! other names too is split in two, those kept as they were and the others made `pub` (a module
//! under it may re-export them). Each file is edited in place, at the spans syn reports, so its
//! text is otherwise unchanged.
//!
//! And of the methods (an inherent `impl`'s functions) the ones a patched copy may call: named in
//! METHODS (what the mods' code calls, one a line) or called in the body of a function TARGETS
//! lists (the functions the mods patch, whose copies are compiled outside their crate). Such a
//! method is made pub only where no trait in the DIRs or SOURCES (one folder a line: every
//! package the game is compiled from, the standard library, the mods) declares a method of its
//! name, and its type dereferences to no other (`Deref`). A call that compiled picked an
//! accessible method; one of this name could only have been another type's that the receiver
//! reaches by dereferencing past this type, or a trait's: with neither, no call that compiled
//! reaches this method from outside, and every call picks what it picked before. A macro's
//! `fn NAME`, and a file syn can't read, count as a trait's.
//!
//!     horizon-pe-widen SKIP METHODS TARGETS SOURCES DIR...
use proc_macro2::{LineColumn, Span};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;

enum Edit {
    Insert(LineColumn),
    Replace(LineColumn, LineColumn),
    /// The text from the first place to the second, replaced by this.
    Text(LineColumn, LineColumn, String),
}

struct Widen<'a> {
    macros: &'a BTreeSet<String>,
    skip: &'a BTreeSet<String>,
    /// The methods' names a copy may call.
    methods: &'a BTreeSet<String>,
    survey: &'a Survey,
    edits: Vec<Edit>,
}

/// What every source read says about methods' names and types.
#[derive(Default)]
struct Survey {
    /// The names a trait declares a method by (or may: a macro's `fn NAME`, a file not read).
    trait_methods: BTreeSet<String>,
    /// The types, by name, that dereference to another: `impl Deref`/`DerefMut for` them, a
    /// derive naming `Deref`, or named in a macro or a file not read that names `Deref`.
    deref: BTreeSet<String>,
}

impl<'ast> syn::visit::Visit<'ast> for Survey {
    fn visit_item_trait(&mut self, t: &'ast syn::ItemTrait) {
        for item in &t.items {
            if let syn::TraitItem::Fn(f) = item {
                self.trait_methods.insert(f.sig.ident.to_string());
            }
        }
        syn::visit::visit_item_trait(self, t);
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if let Some((_, path, _)) = &i.trait_ {
            let deref = path
                .segments
                .last()
                .is_some_and(|s| s.ident == "Deref" || s.ident == "DerefMut");
            if deref && let Some(name) = type_name(&i.self_ty) {
                self.deref.insert(name);
            }
        }
        syn::visit::visit_item_impl(self, i);
    }

    fn visit_item_struct(&mut self, s: &'ast syn::ItemStruct) {
        if derives_deref(&s.attrs) {
            self.deref.insert(s.ident.to_string());
        }
        syn::visit::visit_item_struct(self, s);
    }

    fn visit_item_enum(&mut self, e: &'ast syn::ItemEnum) {
        if derives_deref(&e.attrs) {
            self.deref.insert(e.ident.to_string());
        }
        syn::visit::visit_item_enum(self, e);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.unread(&m.tokens.to_string());
    }
}

impl Survey {
    /// Text whose items can't be told apart: every `fn NAME` in it counts as a trait's, and
    /// where it names `Deref`, every type-like name in it as dereferencing.
    fn unread(&mut self, text: &str) {
        let words: Vec<&str> = text
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        for pair in words.windows(2) {
            if pair[0] == "fn" {
                self.trait_methods.insert(pair[1].trim_start_matches("r#").to_owned());
            }
        }
        if text.contains("Deref") {
            for word in &words {
                if word.starts_with(|c: char| c.is_ascii_uppercase()) {
                    self.deref.insert((*word).to_owned());
                }
            }
        }
    }
}

fn derives_deref(attrs: &[syn::Attribute]) -> bool {
    use quote::ToTokens;
    attrs
        .iter()
        .any(|a| a.path().is_ident("derive") && a.to_token_stream().to_string().contains("Deref"))
}

/// The name of the type an `impl` is for: its path's last segment (through a reference).
fn type_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        syn::Type::Reference(r) => type_name(&r.elem),
        syn::Type::Paren(p) => type_name(&p.elem),
        syn::Type::Group(g) => type_name(&g.elem),
        _ => None,
    }
}

/// The names a function body calls or names: methods, paths' ends, and every word of its
/// macros (`format!`'s arguments are tokens to syn).
#[derive(Default)]
struct Calls(BTreeSet<String>);

impl<'ast> syn::visit::Visit<'ast> for Calls {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.0.insert(call.method.to_string());
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if let Some(last) = path.segments.last() {
            self.0.insert(last.ident.to_string());
        }
        syn::visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        let text = m.tokens.to_string();
        for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if !word.is_empty() {
                self.0.insert(word.to_owned());
            }
        }
    }
}

/// The type (if any) and the name of a target (`horizon_client_render::mesher::Mesher<'_>::mesh`:
/// `Mesher`, `mesh`), its generic arguments left out.
fn target_parts(target: &str) -> (Option<String>, String) {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in target.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let parts: Vec<&str> = plain.split("::").map(str::trim).filter(|p| !p.is_empty()).collect();
    let name = parts.last().map_or(String::new(), |p| (*p).to_owned());
    let owner = parts
        .len()
        .checked_sub(2)
        .map(|i| parts[i])
        .filter(|p| p.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|p| p.split_whitespace().last().unwrap_or(p).to_owned());
    (owner, name)
}

/// What the bodies of the functions `targets` names call, in `items`.
fn target_calls(items: &[syn::Item], targets: &[(Option<String>, String)], calls: &mut Calls) {
    use syn::visit::Visit;
    for item in items {
        match item {
            syn::Item::Fn(f) => {
                let name = f.sig.ident.to_string();
                if targets.iter().any(|(owner, n)| owner.is_none() && *n == name) {
                    calls.visit_block(&f.block);
                }
            }
            syn::Item::Impl(i) => {
                let owner = type_name(&i.self_ty);
                for item in &i.items {
                    if let syn::ImplItem::Fn(f) = item {
                        let name = f.sig.ident.to_string();
                        if targets.iter().any(|(o, n)| *n == name && o.is_some() && *o == owner) {
                            calls.visit_block(&f.block);
                        }
                    }
                }
            }
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    target_calls(inner, targets, calls);
                }
            }
            _ => {}
        }
    }
}

/// The std prelude's names (2021 and 2024): an item of one of these names stays as it is.
const PRELUDE: &[&str] = &[
    "Option", "Some", "None", "Result", "Ok", "Err", "Vec", "String", "Box", "ToString",
    "ToOwned", "Clone", "Copy", "Send", "Sync", "Sized", "Unpin", "Default", "Drop", "Eq",
    "PartialEq", "Ord", "PartialOrd", "Fn", "FnMut", "FnOnce", "Iterator", "IntoIterator",
    "DoubleEndedIterator", "ExactSizeIterator", "Extend", "From", "Into", "TryFrom", "TryInto",
    "AsRef", "AsMut", "FromIterator", "drop", "Future", "IntoFuture",
];

impl Widen<'_> {
    /// A name left as it is: the prelude's, a crate's or a `macro_rules!` macro's.
    fn held(&self, name: &str) -> bool {
        PRELUDE.contains(&name) || self.skip.contains(name) || self.macros.contains(name)
    }

    fn named(&mut self, name: &syn::Ident, vis: &syn::Visibility, next: Span) {
        let name = name.to_string();
        if !PRELUDE.contains(&name.as_str()) && !self.skip.contains(&name) {
            self.vis(vis, next);
        }
    }

    fn vis(&mut self, vis: &syn::Visibility, next: Span) {
        match vis {
            syn::Visibility::Public(_) => {}
            syn::Visibility::Inherited => self.edits.push(Edit::Insert(next.start())),
            syn::Visibility::Restricted(r) => self.edits.push(Edit::Replace(
                r.pub_token.span.start(),
                r.paren_token.span.close().end(),
            )),
        }
    }

    fn items(&mut self, items: &[syn::Item]) {
        // The modules this one declares, by name.
        let mods: BTreeSet<String> = items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Mod(m) => Some(m.ident.to_string()),
                _ => None,
            })
            .collect();
        for item in items {
            match item {
                syn::Item::Fn(f) => self.named(&f.sig.ident, &f.vis, f.sig.span()),
                syn::Item::Struct(s) => self.named(&s.ident, &s.vis, s.struct_token.span),
                syn::Item::Union(u) => self.named(&u.ident, &u.vis, u.union_token.span),
                syn::Item::Enum(e) => self.named(&e.ident, &e.vis, e.enum_token.span),
                syn::Item::Const(c) => self.named(&c.ident, &c.vis, c.const_token.span),
                syn::Item::Static(s) => self.named(&s.ident, &s.vis, s.static_token.span),
                syn::Item::Type(t) => self.named(&t.ident, &t.vis, t.type_token.span),
                syn::Item::Trait(t) => {
                    let next = t
                        .unsafety
                        .map(|u| u.span)
                        .or(t.auto_token.map(|a| a.span))
                        .unwrap_or(t.trait_token.span);
                    self.named(&t.ident, &t.vis, next);
                }
                syn::Item::Impl(i) if i.trait_.is_none() => {
                    let derefs = type_name(&i.self_ty)
                        .is_none_or(|name| self.survey.deref.contains(&name));
                    for item in &i.items {
                        if let syn::ImplItem::Fn(f) = item {
                            let name = f.sig.ident.to_string();
                            if !derefs
                                && self.methods.contains(&name)
                                && !self.survey.trait_methods.contains(&name)
                            {
                                self.vis(&f.vis, f.sig.span());
                            }
                        }
                    }
                }
                syn::Item::Mod(m) => {
                    self.named(&m.ident, &m.vis, m.mod_token.span);
                    if let Some((_, inner)) = &m.content {
                        self.items(inner);
                    }
                }
                syn::Item::Use(u) => {
                    if matches!(u.vis, syn::Visibility::Public(_)) {
                        continue;
                    }
                    let held = |name: &str| self.held(name) || mods.contains(name);
                    let kept = split(&u.tree, None, &held, true);
                    let opened = split(&u.tree, None, &held, false);
                    match (kept, opened) {
                        (None, Some(_)) => self.vis(&u.vis, u.use_token.span),
                        (Some(kept), Some(opened)) => {
                            use quote::quote;
                            let (attrs, vis, colon) = (&u.attrs, &u.vis, &u.leading_colon);
                            let text = quote!(
                                #vis use #colon #kept;
                                #(#attrs)* pub use #colon #opened;
                            )
                            .to_string();
                            let from = match &u.vis {
                                syn::Visibility::Restricted(r) => r.pub_token.span.start(),
                                _ => u.use_token.span.start(),
                            };
                            self.edits.push(Edit::Text(from, u.semi_token.span.end(), text));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

/// The part of a `use` tree whose names `held` says (`want` true) or does not say (`want` false)
/// are held, or None when nothing of it is. A name is what the `use` brings in (`self`: the
/// module before it) and, for a rename, the name it comes by too; a glob is held.
fn split(
    tree: &syn::UseTree,
    last: Option<&syn::Ident>,
    held: &dyn Fn(&str) -> bool,
    want: bool,
) -> Option<syn::UseTree> {
    let name = |ident: &syn::Ident| {
        if ident == "self" {
            last.map(|l| l.to_string()).unwrap_or_default()
        } else {
            ident.to_string()
        }
    };
    match tree {
        syn::UseTree::Path(p) => split(&p.tree, Some(&p.ident), held, want).map(|t| {
            syn::UseTree::Path(syn::UsePath {
                tree: Box::new(t),
                ..p.clone()
            })
        }),
        syn::UseTree::Group(g) => {
            let items: syn::punctuated::Punctuated<syn::UseTree, syn::Token![,]> = g
                .items
                .iter()
                .filter_map(|t| split(t, last, held, want))
                .collect();
            (!items.is_empty()).then(|| {
                syn::UseTree::Group(syn::UseGroup {
                    brace_token: g.brace_token,
                    items,
                })
            })
        }
        syn::UseTree::Name(n) => (held(&name(&n.ident)) == want).then(|| tree.clone()),
        syn::UseTree::Rename(r) => {
            let is_held = held(&name(&r.ident)) || held(&r.rename.to_string());
            (is_held == want).then(|| tree.clone())
        }
        syn::UseTree::Glob(_) => want.then(|| tree.clone()),
    }
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn lines_of(path: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| {
            eprintln!("horizon-pe-widen: {}: {e}", path.display());
            std::process::exit(1);
        })
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn offset(text: &str, lines: &[usize], at: LineColumn) -> usize {
    let start = lines[at.line - 1];
    text[start..]
        .char_indices()
        .nth(at.column)
        .map_or(text.len(), |(i, _)| start + i)
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() < 5 {
        eprintln!("usage: horizon-pe-widen SKIP METHODS TARGETS SOURCES DIR...");
        std::process::exit(2);
    }
    let skip = lines_of(&args[0]);
    let mut wanted = lines_of(&args[1]);
    let targets: Vec<(Option<String>, String)> =
        lines_of(&args[2]).iter().map(|t| target_parts(t)).collect();
    let sources = lines_of(&args[3]);
    let dirs = &args[4..];
    let mut all = Vec::new();
    for dir in dirs {
        files(dir, &mut all);
    }
    // What the patched functions' bodies call, as the game has them.
    let mut calls = Calls::default();
    for file in &all {
        if let Ok(parsed) = syn::parse_file(&std::fs::read_to_string(file).unwrap_or_default()) {
            target_calls(&parsed.items, &targets, &mut calls);
        }
    }
    let from_targets = calls.0.len();
    wanted.extend(calls.0);
    // Every source, the DIRs among them (a folder listed twice, or inside another, is read once).
    let mut read = Vec::new();
    for dir in dirs.iter().cloned().chain(sources.iter().map(PathBuf::from)) {
        if !dir.is_dir() {
            eprintln!("horizon-pe-widen: {} is not a folder", dir.display());
            std::process::exit(1);
        }
        files(&dir, &mut read);
    }
    let read: BTreeSet<PathBuf> = read.into_iter().filter_map(|f| f.canonicalize().ok()).collect();
    let mut survey = Survey::default();
    let mut unread = 0usize;
    for file in &read {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        match syn::parse_file(&text) {
            Ok(parsed) => syn::visit::Visit::visit_file(&mut survey, &parsed),
            Err(_) => {
                unread += 1;
                survey.unread(&text);
            }
        }
    }
    let mut macros = BTreeSet::new();
    for file in &all {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let mut rest = text.as_str();
        while let Some(at) = rest.find("macro_rules!") {
            rest = &rest[at + "macro_rules!".len()..];
            let name: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                macros.insert(name);
            }
        }
    }
    let (mut widened, mut changed) = (0usize, 0usize);
    for file in &all {
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("horizon-pe-widen: {}: {e}", file.display());
                std::process::exit(1);
            }
        };
        // A file syn can't read (a fragment `include!`d elsewhere) is left as it is.
        let Ok(parsed) = syn::parse_file(&text) else {
            continue;
        };
        let mut widen = Widen {
            macros: &macros,
            skip: &skip,
            methods: &wanted,
            survey: &survey,
            edits: Vec::new(),
        };
        widen.items(&parsed.items);
        if widen.edits.is_empty() {
            continue;
        }
        let lines: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut spans: Vec<(usize, usize, &str)> = widen
            .edits
            .iter()
            .map(|edit| match edit {
                Edit::Insert(at) => {
                    let at = offset(&text, &lines, *at);
                    (at, at, "pub ")
                }
                Edit::Replace(from, to) => {
                    (offset(&text, &lines, *from), offset(&text, &lines, *to), "pub")
                }
                Edit::Text(from, to, with) => (
                    offset(&text, &lines, *from),
                    offset(&text, &lines, *to),
                    with.as_str(),
                ),
            })
            .collect();
        spans.sort_by(|a, b| b.0.cmp(&a.0));
        let mut out = text.clone();
        for (from, to, with) in &spans {
            out.replace_range(*from..*to, with);
        }
        if let Err(e) = std::fs::write(file, out) {
            eprintln!("horizon-pe-widen: {}: {e}", file.display());
            std::process::exit(1);
        }
        widened += spans.len();
        changed += 1;
    }
    println!(
        "horizon-pe-widen: {widened} visibilities made pub in {changed} files; {} names a copy \
         may call ({from_targets} from {} patched functions' bodies); {} files read ({unread} \
         not parsed), {} names traits declare, {} types that dereference",
        wanted.len(),
        targets.len(),
        read.len(),
        survey.trait_methods.len(),
        survey.deref.len()
    );
}
