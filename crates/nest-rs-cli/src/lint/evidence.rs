//! What a file declares, and what gives each type its role: the decorator it
//! carries, the trait it implements or the type it aliases, counted only where
//! the file's imports lead that path to the framework.

use std::collections::BTreeMap;

use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::{Attribute, Item, Meta, Token, UseTree, Visibility};

use super::role::{Declared, Evidence, Role};
use crate::naming::Transport;

/// One file, as the rules read it: an item only a test build reads is not in it.
#[derive(Debug, Default)]
pub(super) struct Source {
    /// Every top-level type, trait and alias, in source order.
    pub(super) types: Vec<Declared>,
    /// Those a vocabulary file is judged by: no alias, no union.
    pub(super) vocabulary: Vec<String>,
    /// Each name the file's imports bind, a glob's aside, with the path it stands for.
    pub(super) imported: BTreeMap<String, Vec<String>>,
    /// Whether the file exports a function, so its stem may name a call.
    pub(super) exports_fn: bool,
}

impl Source {
    pub(super) fn read(file: &syn::File) -> Self {
        let mut source = Self::default();
        if file.attrs.iter().any(is_cfg_test) {
            return source;
        }
        let written: Vec<Item> = file.items.iter().filter_map(items_of).flatten().collect();
        let items = || {
            let own = file.items.iter().chain(&written);
            own.filter(|item| !is_test_only(item))
        };

        let mut imports = Imports::default();
        for item in items() {
            match item {
                Item::Use(item) => imports.add(&item.tree, &[]),
                Item::Fn(item) => source.exports_fn |= is_exported(&item.vis),
                _ => {}
            }
            let Some((name, vocabulary)) = declared_by(item) else {
                continue;
            };
            if vocabulary {
                source.vocabulary.push(name.clone());
            }
            if source.of(&name).is_none() {
                source.types.push(Declared {
                    name,
                    evidence: Vec::new(),
                });
            }
        }
        imports.declared = source.types.iter().map(|ty| ty.name.clone()).collect();

        for item in items() {
            source.read_type(item, &imports);
        }
        for item in items() {
            source.read_impl(item, &imports);
        }
        source.imported = imports.named;
        source
    }

    fn read_type(&mut self, item: &Item, imports: &Imports) {
        match item {
            Item::Struct(item) => {
                let name = item.ident.unraw().to_string();
                let service = name.ends_with(Role::Service.word());
                self.give(
                    &name,
                    imports.decorators(&item.attrs, |decorator| match decorator {
                        "module" => Some(Role::Module),
                        "config" => Some(Role::Config),
                        "mail" => Some(Role::Mail),
                        "interceptor" => Some(Role::Interceptor),
                        "injectable" if service => Some(Role::Service),
                        _ => paired(decorator),
                    }),
                );
            }
            Item::Type(item) if is_exported(&item.vis) => {
                let aliased = path_of(&item.ty)
                    .and_then(|path| imports.framework(path))
                    .and_then(|target| {
                        let layers = [
                            Role::Guard,
                            Role::Interceptor,
                            Role::ExceptionFilter,
                            Role::Strategy,
                        ];
                        let role = layers
                            .into_iter()
                            .find(|role| target.ends_with(role.word()))?;
                        let mark = format!("aliases `{target}`");
                        Some(Evidence { role, mark })
                    });
                self.give(&item.ident.unraw().to_string(), aliased);
            }
            _ => {}
        }
    }

    fn read_impl(&mut self, item: &Item, imports: &Imports) {
        let Item::Impl(item) = item else {
            return;
        };
        let Some(name) = path_of(&item.self_ty)
            .filter(|path| path.segments.len() == 1)
            .and_then(last_segment)
        else {
            return;
        };
        if let Some((path, _)) = &item.trait_ {
            let implemented = imports.framework(path).and_then(|written| {
                let role = match written.as_str() {
                    "Guard" => Role::Guard,
                    "Interceptor" => Role::Interceptor,
                    "ExceptionFilter" => Role::ExceptionFilter,
                    "GlobalPipe" => Role::Pipe,
                    "Pipe" | "FieldPipe" => Role::ArgumentPipe,
                    "Strategy" => Role::Strategy,
                    _ => return None,
                };
                let mark = format!("implements `{written}`");
                Some(Evidence { role, mark })
            });
            self.give(&name, implemented);
        } else if !name.ends_with(Role::Service.word()) {
            // A service carrying a hook, a listener or a tick stays one.
            self.give(&name, imports.decorators(&item.attrs, paired));
        }
    }

    fn give(&mut self, name: &str, evidence: impl IntoIterator<Item = Evidence>) {
        if let Some(ty) = self.of(name) {
            ty.evidence.extend(evidence);
        }
    }

    fn of(&mut self, name: &str) -> Option<&mut Declared> {
        self.types.iter_mut().find(|ty| ty.name == name)
    }
}

/// What the file's `use` items bring in.
#[derive(Debug, Default)]
struct Imports {
    /// Each name as the file writes it, with the path it stands for.
    named: BTreeMap<String, Vec<String>>,
    /// Whether a glob brings a framework module's names in.
    framework_glob: bool,
    /// What the file declares itself, which a glob never shadows.
    declared: Vec<String>,
}

impl Imports {
    fn add(&mut self, tree: &UseTree, above: &[String]) {
        let below = |ident: &syn::Ident| {
            let mut path = above.to_vec();
            if ident != "self" {
                path.push(ident.unraw().to_string());
            }
            path
        };
        match tree {
            UseTree::Path(path) => self.add(&path.tree, &below(&path.ident)),
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.add(tree, above);
                }
            }
            UseTree::Name(name) => {
                let path = below(&name.ident);
                if let Some(last) = path.last().cloned() {
                    self.named.insert(last, path);
                }
            }
            UseTree::Rename(rename) => {
                let path = below(&rename.ident);
                self.named.insert(rename.rename.unraw().to_string(), path);
            }
            UseTree::Glob(_) => {
                self.framework_glob |= above.first().is_some_and(|root| is_framework(root));
            }
        }
    }

    /// The real last segment of the framework's item `path` names, or `None`
    /// where it leads elsewhere: a domain's own `Guard` is no guard.
    fn framework(&self, path: &syn::Path) -> Option<String> {
        let first = path.segments.first()?.ident.unraw().to_string();
        let last = last_segment(path)?;
        if is_framework(&first) {
            return Some(last);
        }
        if path.leading_colon.is_some() || matches!(first.as_str(), "crate" | "self" | "super") {
            return None;
        }
        if let Some(imported) = self.named.get(&first) {
            let from_the_framework = imported.first().is_some_and(|root| is_framework(root));
            return if path.segments.len() == 1 {
                imported.last().cloned()
            } else {
                Some(last)
            }
            .filter(|_| from_the_framework);
        }
        (self.framework_glob && !self.declared.contains(&first)).then_some(last)
    }

    fn decorators(
        &self,
        attrs: &[Attribute],
        role_of: impl Fn(&str) -> Option<Role>,
    ) -> Vec<Evidence> {
        attrs
            .iter()
            .filter_map(|attr| self.framework(attr.path()))
            .filter_map(|decorator| {
                Some(Evidence {
                    role: role_of(&decorator)?,
                    mark: format!("carries `#[{decorator}]`"),
                })
            })
            .collect()
    }
}

/// What `#[<decorator>]`, which a pair declares its host by, makes of a type.
pub(super) fn paired(decorator: &str) -> Option<Role> {
    if decorator == "indicators" {
        return Some(Role::Indicator);
    }
    Transport::ALL
        .into_iter()
        .find(|transport| transport.host_decorator() == decorator)
        .map(Role::Host)
}

/// The items a macro in item position is given, which `pin_project!` declares as written;
/// `None` for one that takes anything else.
fn items_of(item: &Item) -> Option<Vec<Item>> {
    let Item::Macro(call) = item else {
        return None;
    };
    if is_test_only(item) {
        return None;
    }
    let given: syn::File = call.mac.parse_body().ok()?;
    Some(given.items)
}

fn is_framework(root: &str) -> bool {
    root == "nest_rs" || root.starts_with("nest_rs_")
}

fn is_exported(vis: &Visibility) -> bool {
    !matches!(vis, Visibility::Inherited)
}

fn path_of(ty: &syn::Type) -> Option<&syn::Path> {
    match ty {
        syn::Type::Path(ty) if ty.qself.is_none() => Some(&ty.path),
        _ => None,
    }
}

fn last_segment(path: &syn::Path) -> Option<String> {
    Some(path.segments.last()?.ident.unraw().to_string())
}

/// The type, trait or alias `item` declares, and whether it is vocabulary.
fn declared_by(item: &Item) -> Option<(String, bool)> {
    let (ident, vocabulary) = match item {
        Item::Struct(item) => (&item.ident, true),
        Item::Enum(item) => (&item.ident, true),
        Item::Trait(item) => (&item.ident, true),
        Item::Union(item) => (&item.ident, false),
        Item::Type(item) => (&item.ident, false),
        _ => return None,
    };
    Some((ident.unraw().to_string(), vocabulary))
}

/// Whether `attr` is a `#[cfg]` only a test build meets.
pub(crate) fn is_cfg_test(attr: &Attribute) -> bool {
    gates_on_test(&attr.meta)
}

/// Whether `meta`, an attribute's, is a `cfg` only a test build meets: `cfg(test)`, or a
/// `cfg(all(…))` holding it.
pub(super) fn gates_on_test(meta: &Meta) -> bool {
    let Meta::List(list) = meta else {
        return false;
    };
    list.path.is_ident("cfg")
        && list
            .parse_args()
            .is_ok_and(|predicate| needs_test(&predicate))
}

fn needs_test(predicate: &Meta) -> bool {
    match predicate {
        Meta::Path(name) => name.is_ident("test"),
        Meta::List(all) if all.path.is_ident("all") => all
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|each| each.iter().any(needs_test)),
        _ => false,
    }
}

/// Whether a `#[cfg]` only a test build meets stands over `item`.
pub(crate) fn is_test_only(item: &Item) -> bool {
    attrs_of(item).iter().any(is_cfg_test)
}

fn attrs_of(item: &Item) -> &[Attribute] {
    match item {
        Item::Struct(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Const(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        // No other item declares, imports or implements what a reader asks for.
        _ => &[],
    }
}
