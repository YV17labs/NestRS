//! What a port's source says an adapter over it may name: its `CrudService`, the
//! entity that service reads, whether `crate::<port>::Entity` resolves, the capability
//! and the queue the port declares, the fact it publishes, its indexes and the names
//! they hold. Read with `syn` over every file the port's module tree declares, as the
//! compiler reads it, since a `use` tree names a file by more spellings than a text
//! search follows. An item only a test build reads is not in it; one under any other
//! `#[cfg]` is, and a build leaving it out refuses the adapter that names it. No code
//! reads such a condition.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::{Ident, ImplItem, Item, LitStr, Token, Type, UseTree, Visibility};

use crate::error::{CliError, CliResult, read_if_exists};
use crate::lint::{canonical, is_cfg_test, is_test_only, path_attribute};
use crate::naming::{Names, Transport};
use crate::scaffold::in_its_own_file;

/// A port's `CrudService`, whose API decides what an adapter may call.
pub(super) struct CrudPort {
    /// The service's type, which a handler injects.
    pub(super) service: String,
    /// The file implementing it.
    pub(super) file: PathBuf,
    /// The file declaring the entity it names, when its source leads to one.
    pub(super) entity: Option<PathBuf>,
}

/// What an adapter reads off a port before writing over it.
pub(super) struct Port {
    pub(super) crud: Option<CrudPort>,
    /// Whether an operation gates on the port's own `Entity`, rather than on a
    /// `#[capability]` written beside its service.
    pub(super) has_entity: bool,
    /// Whether the port's `mod.rs` re-exports its entity, so `crate::<port>::Entity` names it.
    pub(super) names_entity: bool,
    /// The port's module, as `crate::<name>` spells it.
    name: String,
    /// Every module its tree declares, the port's own first.
    modules: Vec<Module>,
}

impl Port {
    /// Read the port `names` at `root`, every module its `mod.rs` declares at any
    /// depth; of several services, the one named for it, else the first by
    /// module path.
    pub(super) fn read(root: &Path, names: &Names) -> CliResult<Self> {
        let index_file = root.join("mod.rs");
        let modules = match parse(&index_file)? {
            Some(index) => tree(&index_file, root, index)?,
            None => Vec::new(),
        };
        let flat = modules
            .first()
            .and_then(|index| flat_entity(&index.items, &names.snake));
        let mut found = Vec::new();
        for module in &modules {
            let at = At {
                module: &module.path,
                port: &names.snake,
            };
            for implemented in crud_impls(&module.items) {
                let entity = implemented
                    .entity
                    .and_then(|named| entity_file(&module.items, &named, at, flat.as_deref()))
                    .map(|relative| root.join(relative));
                found.push(CrudPort {
                    service: implemented.service,
                    file: module.file.clone(),
                    entity,
                });
            }
        }
        let named = names.service();
        let at = found.iter().position(|crud| crud.service == named);
        let crud = found.into_iter().nth(at.unwrap_or(0));
        let declares_entity = modules.iter().any(|module| module.path == ["entity"]);
        let has_entity = crud.is_some() || flat.is_some() || declares_entity;
        Ok(Self {
            crud,
            has_entity,
            names_entity: flat.is_some(),
            name: names.snake.clone(),
            modules,
        })
    }
}

/// The queue a port declares, as the processor under `queue/` names it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct QueuePort {
    /// Its `#[queue]` marker.
    pub(super) marker: String,
    /// Its payload, `None` where the processor reads it as the marker's `Job`.
    pub(super) payload: Option<String>,
    /// The module both are imported from, `crate::<port>` or one below it.
    pub(super) from: String,
    /// The file declaring the marker.
    pub(super) file: PathBuf,
}

/// A fact the port publishes, as the listener under `events/` names it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct FactPort {
    /// The event's type.
    pub(super) event: String,
    /// The module it is imported from, `crate::<port>` or one below it.
    pub(super) from: String,
    /// The file declaring it.
    pub(super) file: PathBuf,
}

/// One struct under `#[queue]`, and the module declaring it.
struct Marker<'a> {
    ident: String,
    name: String,
    job: Type,
    module: &'a Module,
}

impl Marker<'_> {
    /// The payload by its one word, `None` for a type no one word names.
    fn payload(&self) -> Option<String> {
        match &self.job {
            Type::Path(job) if job.qself.is_none() => job.path.get_ident().map(ToString::to_string),
            _ => None,
        }
    }
}

/// Where a name leads: an item of the port, by its module and its name there, or
/// out of what the port's source declares.
#[derive(Debug, PartialEq, Eq)]
enum Named {
    Here(Vec<String>, String),
    Elsewhere,
}

impl Port {
    /// The file holding the module `name` the port's `mod.rs` declares.
    pub(super) fn child(&self, name: &str) -> Option<&Path> {
        self.module(&[name.to_owned()])
            .map(|module| module.file.as_path())
    }

    /// The file of the module `name` the port's `mod.rs` declares in a file of its own,
    /// which a run may add lines to; `None` where it declares none so, or its file is gone.
    pub(super) fn index(&self, name: &str) -> Option<&Path> {
        let declares = |item: &Item| matches!(item, Item::Mod(child) if child.ident == name && in_its_own_file(child));
        let declared = self.modules.first()?.items.iter().any(declares);
        declared.then(|| self.child(name))?
    }

    /// Whether the port's `mod.rs` declares a module `name`, in whatever form.
    pub(super) fn declares(&self, name: &str) -> bool {
        self.modules
            .first()
            .is_some_and(|index| index.declares(name))
    }

    /// Whether the port's `mod.rs` names `name` from the module `capability`, where a run
    /// writes one.
    pub(super) fn holds_capability(&self, name: &str) -> bool {
        let written = Named::Here(vec!["capability".to_owned()], name.to_owned());
        self.named(name, &[], &[]) == Some(written)
    }

    /// Forget the `use` naming `name` from the module `capability`, as the run retiring it
    /// drops that line: what `name` names from anywhere else is then the port's.
    pub(super) fn retire_capability(&mut self, name: &str) {
        let names_it = |item: &Item| {
            leaves(std::slice::from_ref(item))
                .iter()
                .any(|leaf| leaf.path == ["capability"] && leaf.binds.as_deref() == Some(name))
        };
        if let Some(index) = self.modules.first_mut() {
            index.items.retain(|item| !names_it(item));
        }
    }

    /// The file holding what `name` names in the port's module `index`: the one
    /// declaring it, or the index's own for a `use` leading to no declaration of the
    /// port. `None` when it names nothing there, as a `use` of a module whose file is
    /// gone does.
    pub(super) fn holder(&self, index: &[&str], name: &str) -> Option<&Path> {
        let index: Vec<String> = index.iter().map(|word| (*word).to_owned()).collect();
        let module = match self.named(name, &index, &index)? {
            Named::Here(module, _) => module,
            Named::Elsewhere => index,
        };
        self.module(&module).map(|module| module.file.as_path())
    }

    /// The queue the port declares: the `#[queue]` marker named for it, else the one
    /// whose queue is, imported from the first module on the way to it that names it to
    /// `queue/`. `None` when it declares neither; refused when none does.
    pub(super) fn queue(&self, names: &Names) -> CliResult<Option<QueuePort>> {
        let markers = self.markers()?;
        let named_for_it = names.queue();
        let Some(marker) = markers
            .iter()
            .find(|marker| marker.ident == named_for_it)
            .or_else(|| markers.iter().find(|marker| marker.name == names.kebab))
        else {
            return Ok(None);
        };
        let Module {
            file,
            path: declared_in,
            ..
        } = marker.module;
        let processor =
            [Transport::Queue.folder(), Transport::Queue.handler_mod()].map(str::to_owned);
        let Some(from) = self.reached(&marker.ident, declared_in, &processor) else {
            return Err(CliError::QueueUnreachable {
                feature: self.name.clone(),
                marker: marker.ident.clone(),
                path: file.clone(),
            });
        };
        let payload = marker.payload().filter(|payload| {
            let declared = self.named(payload, declared_in, declared_in);
            matches!(declared, Some(Named::Here(..)))
                && self.named(payload, from, &processor) == declared
        });
        Ok(Some(QueuePort {
            marker: marker.ident.clone(),
            payload,
            from: self.spelled(from),
            file: file.clone(),
        }))
    }

    /// The fact the port publishes: the one named for it in any of its files, else the
    /// only one its `event` and `<fact>_event` modules declare; `None` where they declare
    /// none or several. Refused where the one named for it is one no listener can take.
    pub(super) fn fact(&self, names: &Names) -> CliResult<Option<FactPort>> {
        let listener =
            [Transport::Events.folder(), Transport::Events.handler_mod()].map(str::to_owned);
        let mut facts: Vec<FactPort> = Vec::new();
        let mut untaken = None;
        for (module, Published { event, carried }) in self.declared_facts(names) {
            let named_for_it = event == names.event();
            let from = self.reached(&event, &module.path, &listener);
            let Some(from) = from.filter(|_| carried) else {
                if named_for_it {
                    untaken = Some(&module.file);
                }
                continue;
            };
            let fact = FactPort {
                from: self.spelled(from),
                file: module.file.clone(),
                event,
            };
            if named_for_it {
                return Ok(Some(fact));
            }
            // Declared once for each of two builds, it is one fact.
            let again = |held: &FactPort| held.event == fact.event && held.from == fact.from;
            if !facts.iter().any(again) {
                facts.push(fact);
            }
        }
        if let Ok([alone]) = <[FactPort; 1]>::try_from(facts) {
            return Ok(Some(alone));
        }
        match untaken {
            Some(path) => Err(CliError::FactUntaken {
                feature: self.name.clone(),
                event: names.event(),
                path: path.clone(),
            }),
            None => Ok(None),
        }
    }

    /// The name of each fact the port declares, once, whether or not a listener can take it.
    pub(super) fn facts(&self, names: &Names) -> Vec<String> {
        let mut named: Vec<String> = Vec::new();
        for (_, Published { event, .. }) in self.declared_facts(names) {
            if !named.contains(&event) {
                named.push(event);
            }
        }
        named
    }

    /// Each fact the port declares with the module holding it, in module order: every one
    /// its `event` and `<fact>_event` modules declare, and the one named for the port in any
    /// of its files.
    fn declared_facts(&self, names: &Names) -> Vec<(&Module, Published)> {
        let of_events = |first: &String| first == "event" || first.ends_with("_event");
        let mut facts = Vec::new();
        for module in &self.modules {
            let in_events = module.path.first().is_some_and(of_events);
            facts.extend(
                module
                    .items
                    .iter()
                    .filter_map(published)
                    .filter(|fact| in_events || fact.event == names.event())
                    .map(|fact| (module, fact)),
            );
        }
        facts
    }

    /// The first module on the way to `declared_in`, the port's own first, that the module
    /// `from` reaches and that names the item `ident` declared there.
    fn reached<'a>(
        &self,
        ident: &str,
        declared_in: &'a [String],
        from: &[String],
    ) -> Option<&'a [String]> {
        let it = Some(Named::Here(declared_in.to_vec(), ident.to_owned()));
        (0..=declared_in.len())
            .map(|depth| &declared_in[..depth])
            .find(|at| self.opens(at, from) && self.named(ident, at, from) == it)
    }

    /// The module `at` as the crate spells it, `crate::<port>` or one below it.
    fn spelled(&self, at: &[String]) -> String {
        ["crate", self.name.as_str()]
            .into_iter()
            .chain(at.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("::")
    }

    /// Every struct of the port under `#[queue]`; one whose arguments its macro would
    /// refuse refuses the run by its line.
    fn markers(&self) -> CliResult<Vec<Marker<'_>>> {
        let mut markers = Vec::new();
        for module in &self.modules {
            for item in &module.items {
                let Item::Struct(declared) = item else {
                    continue;
                };
                let Some(attribute) = declared.attrs.iter().find(|attribute| {
                    let last = attribute.path().segments.last();
                    last.is_some_and(|last| last.ident == "queue")
                }) else {
                    continue;
                };
                let (name, job) = attribute
                    .parse_args_with(queue_arguments)
                    .map_err(CliError::invalid_port_file(&module.file))?;
                markers.push(Marker {
                    ident: declared.ident.to_string(),
                    name,
                    job,
                    module,
                });
            }
        }
        Ok(markers)
    }

    fn module(&self, path: &[String]) -> Option<&Module> {
        self.modules.iter().find(|module| module.path == path)
    }

    /// What `name` names in the module `at`, as the module `from` reads it there.
    fn named(&self, name: &str, at: &[String], from: &[String]) -> Option<Named> {
        self.follow(name, at, from, &mut HashSet::new())
    }

    /// [`named`](Self::named), as the compiler resolves it: an item declared there, else
    /// the `use` binding it, else a glob of the port's files bringing it in, each
    /// module asked a name once.
    fn follow(
        &self,
        name: &str,
        at: &[String],
        from: &[String],
        seen: &mut HashSet<(Vec<String>, String)>,
    ) -> Option<Named> {
        if !seen.insert((at.to_vec(), name.to_owned())) {
            return None;
        }
        let module = self.module(at)?;
        let declared = module
            .items
            .iter()
            .filter_map(declaration)
            .any(|(vis, ident)| ident == name && self.visible(vis, at, from));
        if declared {
            return Some(Named::Here(at.to_vec(), name.to_owned()));
        }
        let leaves: Vec<Leaf<'_>> = leaves(&module.items)
            .into_iter()
            .filter(|leaf| self.visible(leaf.vis, at, from))
            .collect();
        let bound = leaves
            .iter()
            .find(|leaf| leaf.binds.as_deref() == Some(name));
        if let Some(Leaf {
            path,
            item: Some(item),
            ..
        }) = bound
        {
            return match self.led(path, at) {
                Some(target) if self.is_gone(&target) => None,
                Some(target) => self
                    .follow(item, &target, at, seen)
                    .or(Some(Named::Elsewhere)),
                None => Some(Named::Elsewhere),
            };
        }
        leaves
            .iter()
            .filter(|leaf| leaf.binds.is_none())
            .find_map(|leaf| self.follow(name, &self.led(&leaf.path, at)?, at, seen))
    }

    /// The module of the port `path`, spelled in the module `at`, leads to; `None` out
    /// of the port.
    fn led(&self, path: &[String], at: &[String]) -> Option<Vec<String>> {
        let child = path
            .first()
            .is_some_and(|first| self.module(at).is_some_and(|module| module.declares(first)));
        if child {
            return Some([at, path].concat());
        }
        inside_port(
            path,
            At {
                module: at,
                port: &self.name,
            },
        )
    }

    /// Whether a module on the way to `path` is declared and its file is absent.
    fn is_gone(&self, path: &[String]) -> bool {
        (0..path.len()).any(|at| {
            self.module(&path[..at])
                .is_some_and(|above| above.declares(&path[at]))
                && self.module(&path[..=at]).is_none()
        })
    }

    /// Whether the module `from` reaches the module `path`, each `mod` on the way
    /// visible to it.
    fn opens(&self, path: &[String], from: &[String]) -> bool {
        (0..path.len()).all(|at| {
            self.module(&path[..at]).is_some_and(|above| {
                above.items.iter().any(|item| {
                    matches!(item, Item::Mod(child) if child.ident == path[at]
                        && self.visible(&child.vis, &path[..at], from))
                })
            })
        })
    }

    /// Whether the module `from` sees an item of the module `at` declared `vis`.
    fn visible(&self, vis: &Visibility, at: &[String], from: &[String]) -> bool {
        match vis {
            Visibility::Public(_) => true,
            Visibility::Inherited => from.starts_with(at),
            Visibility::Restricted(to) => {
                let at = At {
                    module: at,
                    port: &self.name,
                };
                inside_port(&words(&to.path), at).is_none_or(|within| from.starts_with(&within))
            }
        }
    }
}

/// A type declared for a fact, by its name.
struct Published {
    event: String,
    /// Whether the bus carries it: `Clone`, and one type.
    carried: bool,
}

/// The fact `item` declares: a struct or an enum called for one.
fn published(item: &Item) -> Option<Published> {
    let (ident, generics, attributes) = match item {
        Item::Struct(item) => (&item.ident, &item.generics, &item.attrs),
        Item::Enum(item) => (&item.ident, &item.generics, &item.attrs),
        _ => return None,
    };
    let name = ident.to_string();
    let named = name
        .strip_suffix("Event")
        .is_some_and(|fact| !fact.is_empty());
    // The bus takes an event that is `Clone + Send + 'static`.
    let cloned = attributes.iter().any(|attribute| {
        let derived = || {
            attribute
                .parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
                .unwrap_or_default()
        };
        attribute.path().is_ident("derive")
            && derived()
                .iter()
                .filter_map(|path| path.segments.last())
                .any(|last| last.ident == "Clone")
    });
    named.then(|| Published {
        carried: cloned && generics.params.is_empty(),
        event: name,
    })
}

/// What `item` declares by name, and how far it is seen.
fn declaration(item: &Item) -> Option<(&Visibility, &Ident)> {
    match item {
        Item::Struct(item) => Some((&item.vis, &item.ident)),
        Item::Enum(item) => Some((&item.vis, &item.ident)),
        Item::Union(item) => Some((&item.vis, &item.ident)),
        Item::Trait(item) => Some((&item.vis, &item.ident)),
        Item::Type(item) => Some((&item.vis, &item.ident)),
        Item::Const(item) => Some((&item.vis, &item.ident)),
        Item::Static(item) => Some((&item.vis, &item.ident)),
        _ => None,
    }
}

const QUEUE_KEYS: &str =
    "`#[queue]` takes `name = \"…\"`, `job = <Payload>` and `encrypted`, and nothing else";

/// `#[queue]`'s `name` and `job`, as its macro reads them; its flag tells a
/// generator nothing.
fn queue_arguments(input: ParseStream<'_>) -> syn::Result<(String, Type)> {
    let (mut name, mut job) = (None, None);
    while !input.is_empty() {
        let key: Ident = input.parse()?;
        if key == "name" {
            input.parse::<Token![=]>()?;
            name = Some(input.parse::<LitStr>()?.value());
        } else if key == "job" {
            input.parse::<Token![=]>()?;
            job = Some(input.parse::<Type>()?);
        } else if key != "encrypted" {
            return Err(syn::Error::new(key.span(), QUEUE_KEYS));
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    name.zip(job).ok_or_else(|| input.error(QUEUE_KEYS))
}

/// The source at `path`, `None` when it is absent; one that does not parse refuses
/// the run.
fn parse(path: &Path) -> CliResult<Option<syn::File>> {
    read_if_exists(path)?
        .map(|source| syn::parse_file(&source).map_err(CliError::invalid_port_file(path)))
        .transpose()
}

/// One module of a port's tree: the file holding it, its path below the port and
/// its items, an inline module's apart from its parent's.
struct Module {
    file: PathBuf,
    path: Vec<String>,
    items: Vec<Item>,
}

impl Module {
    /// Whether it declares a module `name`, in a file of its own or inline.
    fn declares(&self, name: &str) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, Item::Mod(child) if child.ident == name))
    }
}

/// The modules of the port whose `mod.rs` is `index_file`, parsed as `index`,
/// its children in `root`: each module it declares, inline or in a file of its
/// own at any depth, a `#[path]` followed, a file reached twice read once.
/// A file no `mod` declares is no part of the crate and is not read.
fn tree(index_file: &Path, root: &Path, index: syn::File) -> CliResult<Vec<Module>> {
    let mut modules = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(canonical(index_file));
    let mut pending = vec![(
        Module {
            file: index_file.to_path_buf(),
            path: Vec::new(),
            items: built(index.items),
        },
        root.to_path_buf(),
        true,
    )];
    while let Some((module, children, at_file_root)) = pending.pop() {
        for item in &module.items {
            let Item::Mod(declared) = item else {
                continue;
            };
            let mut path = module.path.clone();
            path.push(declared.ident.to_string());
            // The file of a module named for a keyword drops the `r#`.
            let name = declared.ident.unraw().to_string();
            // At a file's top a `#[path]` is read from that file's folder, its
            // own name never added; inside an inline module, from its children's.
            let attributed = path_attribute(&declared.attrs).map(|relative| {
                let from = if at_file_root {
                    module.file.parent().unwrap_or(&children)
                } else {
                    &children
                };
                from.join(relative)
            });
            if let Some((_, items)) = &declared.content {
                // On an inline module a `#[path]` names its children's folder.
                let below = attributed.unwrap_or_else(|| children.join(&name));
                pending.push((
                    Module {
                        file: module.file.clone(),
                        path,
                        items: built(items.clone()),
                    },
                    below,
                    false,
                ));
                continue;
            }
            let (file, below) = match attributed {
                Some(file) => {
                    // A `#[path]` file owns its directory, as a `mod.rs` does.
                    let below = file
                        .parent()
                        .map_or_else(|| children.join(&name), Path::to_path_buf);
                    (file, below)
                }
                None => {
                    let flat = children.join(format!("{name}.rs"));
                    let file = if flat.is_file() {
                        flat
                    } else {
                        children.join(&name).join("mod.rs")
                    };
                    (file, children.join(&name))
                }
            };
            if !seen.insert(canonical(&file)) {
                continue;
            }
            let Some(source) = parse(&file)? else {
                continue;
            };
            if source.attrs.iter().any(is_cfg_test) {
                continue;
            }
            pending.push((
                Module {
                    file,
                    path,
                    items: built(source.items),
                },
                below,
                true,
            ));
        }
        modules.push(module);
    }
    modules.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(modules)
}

/// `items` but those only a test build reads.
fn built(items: Vec<Item>) -> Vec<Item> {
    items
        .into_iter()
        .filter(|item| !is_test_only(item))
        .collect()
}

/// One `impl CrudService for <service>`, and the path its `type Entity` spells.
struct CrudImpl {
    service: String,
    entity: Option<Vec<String>>,
}

fn crud_impls(items: &[Item]) -> Vec<CrudImpl> {
    items
        .iter()
        .filter_map(|item| {
            let Item::Impl(implemented) = item else {
                return None;
            };
            let (contract, _) = implemented.trait_.as_ref()?;
            if contract.segments.last()?.ident != "CrudService" {
                return None;
            }
            let Type::Path(service) = implemented.self_ty.as_ref() else {
                return None;
            };
            let entity = implemented.items.iter().find_map(|item| match item {
                ImplItem::Type(ty) if ty.ident == "Entity" => match &ty.ty {
                    Type::Path(entity) => Some(words(&entity.path)),
                    _ => None,
                },
                _ => None,
            });
            Some(CrudImpl {
                service: service.path.segments.last()?.ident.to_string(),
                entity,
            })
        })
        .collect()
}

fn words(path: &syn::Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect()
}

/// A leaf of a `use` tree: the module path leading to it, and the item it names
/// and the word it binds, `None` for a glob.
struct Leaf<'a> {
    path: Vec<String>,
    item: Option<String>,
    binds: Option<String>,
    vis: &'a Visibility,
}

fn leaves(items: &[Item]) -> Vec<Leaf<'_>> {
    fn walk<'a>(
        tree: &UseTree,
        path: &mut Vec<String>,
        vis: &'a Visibility,
        out: &mut Vec<Leaf<'a>>,
    ) {
        let mut leaf = |item: Option<String>, binds: Option<String>| {
            out.push(Leaf {
                path: path.clone(),
                item,
                binds,
                vis,
            });
        };
        match tree {
            UseTree::Name(name) => {
                leaf(Some(name.ident.to_string()), Some(name.ident.to_string()));
            }
            UseTree::Rename(rename) => {
                leaf(
                    Some(rename.ident.to_string()),
                    Some(rename.rename.to_string()),
                );
            }
            UseTree::Glob(_) => leaf(None, None),
            UseTree::Path(step) => {
                path.push(step.ident.to_string());
                walk(&step.tree, path, vis, out);
                path.pop();
            }
            UseTree::Group(group) => {
                for tree in &group.items {
                    walk(tree, path, vis, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for item in items {
        if let Item::Use(item) = item {
            walk(&item.tree, &mut Vec::new(), &item.vis, &mut out);
        }
    }
    out
}

/// Where a path is spelled: the module below the port, and the port's name.
#[derive(Clone, Copy)]
struct At<'a> {
    module: &'a [String],
    port: &'a str,
}

/// The file the entity `named` in a module's `items` lands in, relative to the
/// port: `flat` when its path reaches the port's own `Entity`, which `mod.rs`
/// re-exports, and none when its path leads out of the port, whose files an
/// adapter alone edits.
fn entity_file(
    items: &[Item],
    named: &[String],
    at: At<'_>,
    flat: Option<&Path>,
) -> Option<PathBuf> {
    let (path, item) = origin(items, named, at)?;
    let inside = inside_port(&path, at)?;
    module_file(&inside).or_else(|| {
        flat.filter(|_| item == "Entity" && inside.is_empty())
            .map(Path::to_path_buf)
    })
}

/// The module path `items` read the entity `named` from, and the item's name
/// there: `named`'s own path, or the `use` binding its one word, or else a glob,
/// which names no word.
fn origin(items: &[Item], named: &[String], at: At<'_>) -> Option<(Vec<String>, String)> {
    let (item, path) = named.split_last()?;
    if !path.is_empty() {
        return Some((path.to_vec(), item.clone()));
    }
    let leaves = leaves(items);
    if let Some(leaf) = leaves.iter().find(|leaf| leaf.binds.as_ref() == Some(item)) {
        return Some((leaf.path.clone(), leaf.item.clone()?));
    }
    let globs = || leaves.iter().filter(|leaf| leaf.binds.is_none());
    globs()
        .find(|leaf| inside_port(&leaf.path, at).is_some_and(|in_it| module_file(&in_it).is_some()))
        .or_else(|| globs().next())
        .map(|leaf| (leaf.path.clone(), item.clone()))
}

/// What `path`, spelled in the module `at`, names inside the port, from its
/// root: `crate::<port>…`, or `self` and each `super` resolved from where it is
/// spelled; `None` for a path leading out of the port.
fn inside_port(path: &[String], at: At<'_>) -> Option<Vec<String>> {
    match path {
        [root, port, inside @ ..] if root == "crate" && port == at.port => Some(inside.to_vec()),
        [first, ..] if first == "super" || first == "self" => {
            let mut resolved = at.module.to_vec();
            let mut rest = path;
            while let [word, tail @ ..] = rest {
                match word.as_str() {
                    "super" => {
                        resolved.pop()?;
                    }
                    "self" => {}
                    _ => break,
                }
                rest = tail;
            }
            resolved.extend(rest.iter().cloned());
            Some(resolved)
        }
        _ => None,
    }
}

/// The file a module path inside a port lands in: `entity.rs`, or
/// `entities/<stem>.rs`.
fn module_file(inside: &[String]) -> Option<PathBuf> {
    match inside {
        [module, ..] if module == "entity" => Some(PathBuf::from("entity.rs")),
        [module, stem, ..] if module == "entities" => {
            let file = stem.trim_prefix("r#");
            Some(PathBuf::from(format!("entities/{file}.rs")))
        }
        _ => None,
    }
}

/// The file behind a port's flat `Entity`, read off its `mod.rs`, where a child is
/// named bare, behind `self` or behind `crate::<port>`: what `crate::<port>::Entity`
/// names, and `None` when it names nothing.
fn flat_entity(items: &[Item], snake: &str) -> Option<PathBuf> {
    leaves(items)
        .into_iter()
        .filter(|leaf| {
            matches!(leaf.vis, Visibility::Public(_))
                && leaf.binds.as_deref().is_none_or(|word| word == "Entity")
        })
        .find_map(|leaf| {
            module_file(match leaf.path.as_slice() {
                [head, inside @ ..] if head == "self" => inside,
                [root, port, inside @ ..] if root == "crate" && port == snake => inside,
                path => path,
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(source: &str) -> syn::File {
        syn::parse_file(source).expect("the source parses")
    }

    /// The service of `source`'s `CrudService`, and the file its entity lands in,
    /// spelled in `service.rs` of a port named `posts` whose flat `Entity` comes
    /// from `entity.rs`.
    fn crud(source: &str) -> (String, Option<PathBuf>) {
        crud_in(&["service"], source)
    }

    /// [`crud`], spelled in the module `module` below the port.
    fn crud_in(module: &[&str], source: &str) -> (String, Option<PathBuf>) {
        let source = file(source);
        let module: Vec<String> = module.iter().map(|word| (*word).to_owned()).collect();
        let at = At {
            module: &module,
            port: "posts",
        };
        let implemented = crud_impls(&source.items)
            .into_iter()
            .next()
            .expect("an impl");
        let entity = implemented
            .entity
            .and_then(|named| entity_file(&source.items, &named, at, Some(Path::new("entity.rs"))));
        (implemented.service, entity)
    }

    #[test]
    fn a_renamed_import_leads_to_the_lone_entity() {
        let (service, entity) = crud(
            "use super::entity::{CreatePost, Entity as Post};\n\
             pub struct PostsService;\n\
             impl CrudService for PostsService { type Entity = Post; }\n",
        );
        assert_eq!(service, "PostsService");
        assert_eq!(entity, Some(PathBuf::from("entity.rs")));
    }

    #[test]
    fn a_moved_entity_is_read_at_its_new_file() {
        for (module, file) in [
            ("post", "entities/post.rs"),
            ("r#match", "entities/match.rs"),
        ] {
            let (_, entity) = crud(&format!(
                "use super::entities::{module}::{{Entity as Post}};\n\
                 impl CrudService for PostsService {{ type Entity = Post; }}\n",
            ));
            assert_eq!(entity, Some(PathBuf::from(file)));
        }
    }

    #[test]
    fn a_service_in_a_folder_reads_a_level_further_up() {
        let (_, entity) = crud_in(
            &["services", "articles"],
            "use super::super::entities::post::Entity;\n\
             impl CrudService for ArticlesService { type Entity = Entity; }\n",
        );
        assert_eq!(entity, Some(PathBuf::from("entities/post.rs")));
    }

    /// A `super` climbs from where it is spelled: from `services/articles.rs`
    /// one level up is the folder, whose `entity` is no file of the port's.
    #[test]
    fn a_super_climbs_from_the_module_it_is_spelled_in() {
        for (module, source, expected) in [
            (
                &["services", "articles"][..],
                "use super::entity::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
                None,
            ),
            (
                &["store"][..],
                "use self::super::entity::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
                Some(PathBuf::from("entity.rs")),
            ),
            (
                &[][..],
                "use super::entity::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
                None,
            ),
            (
                &[][..],
                "impl CrudService for S { type Entity = self::entity::Entity; }\n",
                Some(PathBuf::from("entity.rs")),
            ),
        ] {
            assert_eq!(crud_in(module, source).1, expected, "{module:?}: {source}");
        }
    }

    #[test]
    fn a_path_spelled_at_the_impl_is_read_there() {
        let (_, entity) = crud(
            "impl nest_rs::seaorm::CrudService for S { type Entity = super::entities::tag::Entity; }\n",
        );
        assert_eq!(entity, Some(PathBuf::from("entities/tag.rs")));
    }

    #[test]
    fn a_glob_leads_where_it_globs() {
        let (_, entity) =
            crud("use super::entity::*;\nimpl CrudService for S { type Entity = Entity; }\n");
        assert_eq!(entity, Some(PathBuf::from("entity.rs")));
    }

    #[test]
    fn the_port_s_own_entity_is_its_flat_one() {
        for source in [
            "use super::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
            "use crate::posts::Entity as Post;\nimpl CrudService for S { type Entity = Post; }\n",
            "use super::*;\nimpl CrudService for S { type Entity = Entity; }\n",
            "use crate::posts::entity::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
            "impl CrudService for S { type Entity = crate::posts::entity::Entity; }\n",
        ] {
            let (_, entity) = crud(source);
            assert_eq!(entity, Some(PathBuf::from("entity.rs")), "{source}");
        }
    }

    #[test]
    fn a_source_that_leads_elsewhere_names_no_file() {
        for source in [
            "use other::place::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
            "use crate::other::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
            "use crate::other::entity::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
            "use super::other::entity::Entity;\nimpl CrudService for S { type Entity = Entity; }\n",
            "use crate::other::entities::post::*;\nimpl CrudService for S { type Entity = Entity; }\n",
            "impl CrudService for S { type Entity = crate::other::entity::Entity; }\n",
            "impl CrudService for S { type Entity = other::entity::Entity; }\n",
            "impl CrudService for S { type Entity = Entity; }\n",
            "impl CrudService for S {}\n",
        ] {
            assert_eq!(crud(source).1, None, "{source}");
        }
    }

    /// Every module the port's tree declares, by the path the compiler gives it:
    /// a file beside `mod.rs`, a folder's `mod.rs`, a file owning a folder, an
    /// inline module, a `#[path]` on a file or on an inline module, which names
    /// its children's folder; a file no `mod` names, or one under `#[cfg(test)]`, is
    /// none of them, and each that does not parse sits where a build reads nothing.
    #[test]
    fn the_tree_is_every_module_the_port_declares_and_nothing_else() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path();
        let write = |relative: &str, source: &str| {
            let file = root.join(relative);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("its folder");
            std::fs::write(file, source).expect("written");
        };
        write(
            "mod.rs",
            "mod store;\nmod services;\nmod nested;\n#[path = \"legacy/writer.rs\"]\nmod writer;\n\
             mod inline {\n    mod deeper;\n    #[path = \"moved\"]\n    mod shifted {\n        \
             mod leaf;\n    }\n}\n#[path = \"pathed\"]\nmod relocated {\n    mod item;\n}\n\
             mod r#match;\n#[cfg(test)]\nmod checks;\n",
        );
        write("store.rs", "");
        write("match.rs", "");
        write(
            "services.rs",
            "mod articles;\n#[path = \"kept\"]\nmod grouped {\n    mod one;\n}\n",
        );
        write("services/articles.rs", "");
        write("nested/mod.rs", "mod inner;\n");
        write("nested/inner.rs", "");
        write("legacy/writer.rs", "mod part;\n");
        write("legacy/part.rs", "");
        write("inline/deeper.rs", "");
        write("inline/moved/leaf.rs", "");
        write("pathed/item.rs", "");
        write("kept/one.rs", "");
        for unread in [
            "stray.rs",
            "checks.rs",
            "inline/shifted/leaf.rs",
            "relocated/item.rs",
            "services/grouped/one.rs",
            "services/kept/one.rs",
        ] {
            write(unread, "fn half(\n");
        }

        let index = parse(&root.join("mod.rs"))
            .expect("parses")
            .expect("present");
        let modules = tree(&root.join("mod.rs"), root, index).expect("the tree reads");
        let read: Vec<(String, PathBuf)> = modules
            .iter()
            .map(|module| {
                (
                    module.path.join("::"),
                    module.file.strip_prefix(root).expect("below").to_path_buf(),
                )
            })
            .collect();
        let expected: Vec<(String, PathBuf)> = [
            ("", "mod.rs"),
            ("inline", "mod.rs"),
            ("inline::deeper", "inline/deeper.rs"),
            ("inline::shifted", "mod.rs"),
            ("inline::shifted::leaf", "inline/moved/leaf.rs"),
            ("nested", "nested/mod.rs"),
            ("nested::inner", "nested/inner.rs"),
            ("r#match", "match.rs"),
            ("relocated", "mod.rs"),
            ("relocated::item", "pathed/item.rs"),
            ("services", "services.rs"),
            ("services::articles", "services/articles.rs"),
            ("services::grouped", "services.rs"),
            ("services::grouped::one", "kept/one.rs"),
            ("store", "store.rs"),
            ("writer", "legacy/writer.rs"),
            ("writer::part", "legacy/part.rs"),
        ]
        .into_iter()
        .map(|(path, file)| (path.to_owned(), PathBuf::from(file)))
        .collect();
        assert_eq!(read, expected);
    }

    #[test]
    fn a_crud_service_in_an_inline_module_is_read_where_it_is_spelled() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(
            dir.path().join("mod.rs"),
            "mod entity;\npub use entity::*;\nmod write {\n    \
             impl CrudService for PostsService { type Entity = super::entity::Entity; }\n}\n",
        )
        .expect("written");
        std::fs::write(dir.path().join("entity.rs"), "").expect("written");

        let port = Port::read(dir.path(), &Names::parse("posts")).expect("the port reads");

        let crud = port.crud.expect("the inline module's service");
        assert_eq!(crud.service, "PostsService");
        assert_eq!(crud.entity, Some(dir.path().join("entity.rs")));
    }

    /// The port `posts` holding `files`, each by its path in it.
    fn port(files: &[(&str, &str)]) -> (tempfile::TempDir, Port) {
        let dir = tempfile::tempdir().expect("a temp dir");
        for (file, source) in files {
            let file = dir.path().join(file);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("its folder");
            std::fs::write(file, source).expect("written");
        }
        let port = Port::read(dir.path(), &Names::parse("posts")).expect("the port reads");
        (dir, port)
    }

    const PUBLISH: &str = "pub struct PublishCommand;\n\
        #[queue(name = \"posts\", job = PublishCommand)]\npub struct PostsQueue;\n";

    #[test]
    fn a_queue_is_the_port_s_by_its_marker_or_its_name_and_read_where_queue_reaches_it() {
        let in_a_folder = |index| {
            vec![
                ("mod.rs", index),
                (
                    "commands/mod.rs",
                    "mod publish;\npub use publish::{PostsQueue, PublishCommand};\n",
                ),
                ("commands/publish.rs", PUBLISH),
            ]
        };
        let command = |index, command| vec![("mod.rs", index), ("command.rs", command)];
        for (files, expected) in [
            (
                in_a_folder(
                    "mod commands;\npub use commands::{\n    PostsQueue,\n    PublishCommand,\n};\n",
                ),
                Some((
                    "PostsQueue",
                    Some("PublishCommand"),
                    "crate::posts",
                    "commands/publish.rs",
                )),
            ),
            (
                command("mod command;\npub use command::*;\n", PUBLISH),
                Some((
                    "PostsQueue",
                    Some("PublishCommand"),
                    "crate::posts",
                    "command.rs",
                )),
            ),
            (
                command(
                    "#[cfg(feature = \"billing\")]\nmod command;\n\
                     #[cfg(feature = \"billing\")]\npub use command::*;\n",
                    PUBLISH,
                ),
                Some((
                    "PostsQueue",
                    Some("PublishCommand"),
                    "crate::posts",
                    "command.rs",
                )),
            ),
            (
                in_a_folder("mod commands;\n"),
                Some((
                    "PostsQueue",
                    Some("PublishCommand"),
                    "crate::posts::commands",
                    "commands/publish.rs",
                )),
            ),
            (
                command(
                    "mod command;\npub use command::IndexQueue;\n",
                    "#[nest_rs::queue::queue(name = \"posts\", job = Vec<String>)]\n\
                     pub struct IndexQueue;\n",
                ),
                Some(("IndexQueue", None, "crate::posts", "command.rs")),
            ),
            (
                command(
                    "mod command;\npub use command::*;\n",
                    "pub struct PublishCommand;\n\
                     #[queue(encrypted, name = \"posts\", job = PublishCommand)]\npub struct PostsQueue;\n",
                ),
                Some((
                    "PostsQueue",
                    Some("PublishCommand"),
                    "crate::posts",
                    "command.rs",
                )),
            ),
            (
                command(
                    "mod command;\npub use command::*;\n",
                    "#[queue(name = \"posts\", job = u8, encrypted)]\npub struct IndexQueue;\n",
                ),
                Some(("IndexQueue", None, "crate::posts", "command.rs")),
            ),
            // The ident wins over the wire name.
            (
                command(
                    "mod command;\npub use command::*;\n",
                    "#[queue(name = \"posts\", job = u8)]\npub struct IndexQueue;\n\
                     #[queue(name = \"later\", job = u8)]\npub struct PostsQueue;\n",
                ),
                Some(("PostsQueue", None, "crate::posts", "command.rs")),
            ),
            // A payload the index leaves out, then one of another module's.
            (
                command("mod command;\npub use command::PostsQueue;\n", PUBLISH),
                Some(("PostsQueue", None, "crate::posts", "command.rs")),
            ),
            (
                command(
                    "mod command;\npub use command::*;\n",
                    "use crate::orders::PlaceCommand;\n\
                     #[queue(name = \"posts\", job = PlaceCommand)]\npub struct PostsQueue;\n",
                ),
                Some(("PostsQueue", None, "crate::posts", "command.rs")),
            ),
            (
                command(
                    "mod command;\nuse command::PostsQueue;\n",
                    "#[queue(name = \"posts\", job = u8)]\npub(super) struct PostsQueue;\n",
                ),
                Some(("PostsQueue", None, "crate::posts", "command.rs")),
            ),
            (
                command(
                    "mod command;\n",
                    "#[cfg(test)]\n#[queue(name = \"posts\", job = u8)]\npub struct PostsQueue;\n",
                ),
                None,
            ),
            (command("#[cfg(test)]\nmod command;\n", PUBLISH), None),
            (
                command(
                    "mod command;\n",
                    "#[queue(name = \"mail\", job = u8)]\npub struct MailQueue;\n",
                ),
                None,
            ),
        ] {
            let (dir, port) = port(&files);
            let queue = port.queue(&Names::parse("posts")).expect("no refusal");
            assert_eq!(
                queue,
                expected.map(|(marker, payload, from, file)| QueuePort {
                    marker: marker.to_owned(),
                    payload: payload.map(str::to_owned),
                    from: from.to_owned(),
                    file: dir.path().join(file),
                }),
                "{files:?}"
            );
        }
    }

    #[test]
    fn a_queue_no_processor_can_name_or_read_is_refused_by_its_file() {
        let refused = |files: &[(&str, &str)]| {
            let (dir, port) = port(files);
            let refused = port.queue(&Names::parse("posts")).expect_err("refused");
            (dir, refused)
        };
        for files in [
            &[
                ("mod.rs", "mod command;\n"),
                (
                    "command.rs",
                    "#[queue(name = \"posts\", job = u8)]\nstruct PostsQueue;\n",
                ),
            ][..],
            &[
                ("mod.rs", "mod commands;\n"),
                ("commands/mod.rs", "mod publish;\n"),
                ("commands/publish.rs", PUBLISH),
            ][..],
        ] {
            let (dir, refused) = refused(files);
            assert!(
                matches!(&refused, CliError::QueueUnreachable { marker, path, .. }
                    if marker == "PostsQueue" && *path == dir.path().join(files.last().expect("a file").0)),
                "{refused}"
            );
        }
        for arguments in [
            "name = \"posts\"",
            "name = \"posts\", payload = String",
            "job = String",
            "name = \"posts\", job = String, encrypted = true",
        ] {
            let source = format!("\n\n#[queue({arguments})]\npub struct PostsQueue;\n");
            let (dir, refused) = refused(&[("mod.rs", "mod command;\n"), ("command.rs", &source)]);
            assert!(
                matches!(&refused, CliError::InvalidPortFile { path, line: 3, .. }
                    if *path == dir.path().join("command.rs")),
                "{arguments}: {refused}"
            );
        }
    }

    #[test]
    fn a_name_is_held_by_the_file_declaring_it_or_by_the_index_importing_it() {
        for (files, index, name, expected) in [
            (
                &[("mod.rs", "pub struct PostsQueue;\n")][..],
                &[][..],
                "PostsQueue",
                Some("mod.rs"),
            ),
            (
                &[
                    ("mod.rs", "mod facts;\npub use facts::Fact as Renamed;\n"),
                    ("facts.rs", "pub struct Fact;\n"),
                ][..],
                &[][..],
                "Renamed",
                Some("facts.rs"),
            ),
            (
                &[
                    ("mod.rs", "mod facts;\npub use facts::*;\n"),
                    ("facts.rs", "pub struct Fact;\nstruct Kept;\n"),
                ][..],
                &[][..],
                "Fact",
                Some("facts.rs"),
            ),
            (
                &[
                    ("mod.rs", "mod facts;\npub use facts::*;\n"),
                    ("facts.rs", "pub struct Fact;\nstruct Kept;\n"),
                ][..],
                &[][..],
                "Kept",
                None,
            ),
            (
                &[
                    ("mod.rs", "mod r#match;\npub use r#match::*;\n"),
                    ("match.rs", "pub struct Fact;\n"),
                ][..],
                &[][..],
                "Fact",
                Some("match.rs"),
            ),
            (
                &[("mod.rs", "pub use crate::orders::PostsQueue;\n")][..],
                &[][..],
                "PostsQueue",
                Some("mod.rs"),
            ),
            (
                &[("mod.rs", "use crate::orders::PostsQueue;\n")][..],
                &[][..],
                "PostsQueue",
                Some("mod.rs"),
            ),
            // What a glob out of the port brings is rustc's to tell.
            (
                &[("mod.rs", "pub use crate::orders::*;\n")][..],
                &[][..],
                "Post",
                None,
            ),
            (
                &[
                    (
                        "mod.rs",
                        "mod facts;\npub use crate::orders::*;\npub use facts::*;\n",
                    ),
                    ("facts.rs", "pub struct Fact;\n"),
                ][..],
                &[][..],
                "Fact",
                Some("facts.rs"),
            ),
            (
                &[
                    ("mod.rs", "mod entity;\npub use entity::CreatePost;\n"),
                    ("entity.rs", ""),
                ][..],
                &[][..],
                "CreatePost",
                Some("mod.rs"),
            ),
            (
                &[("mod.rs", "mod event;\npub use event::PostChangedEvent;\n")][..],
                &[][..],
                "PostChangedEvent",
                None,
            ),
            (
                &[
                    ("mod.rs", "mod commands;\n"),
                    ("commands.rs", "pub struct ProcessPostCommand;\n"),
                ][..],
                &[][..],
                "ProcessPostCommand",
                None,
            ),
            (
                &[
                    ("mod.rs", "mod commands;\n"),
                    ("commands.rs", "pub struct ProcessPostCommand;\n"),
                ][..],
                &["commands"][..],
                "ProcessPostCommand",
                Some("commands.rs"),
            ),
            (
                &[("mod.rs", "pub(crate) const TARGET: &str = \"posts\";\n")][..],
                &[][..],
                "TARGET",
                Some("mod.rs"),
            ),
        ] {
            let (dir, port) = port(files);
            assert_eq!(
                port.holder(index, name),
                expected.map(|file| dir.path().join(file)).as_deref(),
                "`{name}` in {files:?}"
            );
        }
    }

    #[test]
    fn a_module_s_index_is_a_file_of_its_own_the_port_declares() {
        const COMMAND: &str = "pub struct ArchivePostCommand;\n";
        for (files, expected) in [
            (
                &[("mod.rs", "mod commands;\n"), ("commands.rs", COMMAND)][..],
                Some("commands.rs"),
            ),
            (
                &[("mod.rs", "mod commands;\n"), ("commands/mod.rs", COMMAND)][..],
                Some("commands/mod.rs"),
            ),
            (
                &[("mod.rs", "mod commands {\n    mod archive;\n}\n")][..],
                None,
            ),
            (
                &[
                    ("mod.rs", "#[path = \"jobs.rs\"]\nmod commands;\n"),
                    ("jobs.rs", COMMAND),
                ][..],
                None,
            ),
            (
                &[
                    ("mod.rs", "#[cfg(test)]\nmod commands;\n"),
                    ("commands.rs", COMMAND),
                ][..],
                None,
            ),
            (
                &[("mod.rs", "mod service;\n"), ("commands.rs", COMMAND)][..],
                None,
            ),
            (&[("mod.rs", "mod commands;\n")][..], None),
        ] {
            let (dir, port) = port(files);
            assert_eq!(
                port.index("commands"),
                expected.map(|file| dir.path().join(file)).as_deref(),
                "{files:?}"
            );
        }
    }

    #[test]
    fn a_capability_is_the_one_the_port_names_from_its_module() {
        const POST: &str = "pub struct Post;\n";
        for (index, file, held) in [
            (
                "mod capability;\npub use capability::Post;\n",
                "capability.rs",
                true,
            ),
            (
                "mod capability;\npub use capability::*;\n",
                "capability.rs",
                true,
            ),
            ("mod capability;\n", "capability.rs", false),
            ("mod service;\n", "capability.rs", false),
            ("mod author;\npub use author::Post;\n", "author.rs", false),
        ] {
            let (_dir, port) = port(&[("mod.rs", index), (file, POST)]);
            assert_eq!(port.holds_capability("Post"), held, "{index}");
        }
    }

    #[test]
    fn an_entity_is_the_port_s_where_a_mod_declares_it() {
        for (index, file, held) in [
            ("mod entity;\n", "entity.rs", true),
            ("mod entity;\n", "entity/mod.rs", true),
            ("mod service;\n", "entity.rs", false),
        ] {
            let (_dir, port) = port(&[("mod.rs", index), (file, "pub struct Model;\n")]);
            assert_eq!(port.has_entity, held, "{index}");
        }
    }

    #[test]
    fn a_fact_is_the_port_s_by_its_name_or_alone_in_its_event_modules() {
        const PUBLISHED: &str = "#[derive(Debug, Clone)]\npub struct PostPublishedEvent;\n";
        const CHANGED: &str =
            "#[derive(std::clone::Clone)]\npub enum PostChangedEvent {\n    Renamed,\n}\n";
        let both = format!("{PUBLISHED}{CHANGED}");
        let two = format!("{PUBLISHED}#[derive(Clone)]\npub struct PostDeletedEvent;\n");
        let exported = "mod event;\npub use event::*;\n";
        let inline = format!("pub mod event {{\n{PUBLISHED}}}\n");
        let of_two_builds = format!("#[cfg(unix)]\n{PUBLISHED}#[cfg(not(unix))]\n{PUBLISHED}");
        let beside_an_untaken = format!("{PUBLISHED}pub struct PostChangedEvent;\n");
        let published = |from, file| Some(("PostPublishedEvent", from, file));
        for (files, expected) in [
            (
                vec![("mod.rs", exported), ("event.rs", PUBLISHED)],
                published("crate::posts", "event.rs"),
            ),
            (
                vec![("mod.rs", "mod event;\n"), ("event.rs", PUBLISHED)],
                published("crate::posts::event", "event.rs"),
            ),
            (
                vec![
                    ("mod.rs", "mod event;\n"),
                    (
                        "event/mod.rs",
                        "mod published;\npub use published::PostPublishedEvent;\n",
                    ),
                    ("event/published.rs", PUBLISHED),
                ],
                published("crate::posts::event", "event/published.rs"),
            ),
            (
                vec![("mod.rs", inline.as_str())],
                published("crate::posts::event", "mod.rs"),
            ),
            (
                vec![
                    ("mod.rs", "mod post_published_event;\n"),
                    ("post_published_event.rs", PUBLISHED),
                ],
                published(
                    "crate::posts::post_published_event",
                    "post_published_event.rs",
                ),
            ),
            (vec![("mod.rs", exported), ("event.rs", two.as_str())], None),
            (
                vec![("mod.rs", exported), ("event.rs", both.as_str())],
                Some(("PostChangedEvent", "crate::posts", "event.rs")),
            ),
            (
                vec![
                    ("mod.rs", "mod facts;\npub use facts::PostChangedEvent;\n"),
                    ("facts.rs", CHANGED),
                ],
                Some(("PostChangedEvent", "crate::posts", "facts.rs")),
            ),
            (
                vec![
                    ("mod.rs", "mod facts;\npub use facts::*;\n"),
                    ("facts.rs", PUBLISHED),
                ],
                None,
            ),
            (
                vec![("mod.rs", exported), ("event.rs", of_two_builds.as_str())],
                published("crate::posts", "event.rs"),
            ),
            (
                vec![
                    (
                        "mod.rs",
                        "#[cfg(feature = \"billing\")]\nmod event;\n\
                         #[cfg(feature = \"billing\")]\npub use event::*;\n",
                    ),
                    ("event.rs", PUBLISHED),
                ],
                published("crate::posts", "event.rs"),
            ),
            (
                vec![
                    ("mod.rs", exported),
                    ("event.rs", beside_an_untaken.as_str()),
                ],
                published("crate::posts", "event.rs"),
            ),
            // None the bus takes, or `events/` names.
            (
                vec![
                    ("mod.rs", exported),
                    (
                        "event.rs",
                        "#[derive(Debug)]\npub struct PostPublishedEvent;\n",
                    ),
                ],
                None,
            ),
            (
                vec![
                    ("mod.rs", exported),
                    (
                        "event.rs",
                        "#[derive(Clone)]\npub struct PostPublishedEvent<T>(pub T);\n",
                    ),
                ],
                None,
            ),
            (
                vec![
                    ("mod.rs", exported),
                    ("event.rs", "#[derive(Clone)]\nstruct PostPublishedEvent;\n"),
                ],
                None,
            ),
            (
                vec![
                    ("mod.rs", exported),
                    (
                        "event.rs",
                        "#[cfg(test)]\n#[derive(Clone)]\npub struct PostPublishedEvent;\n",
                    ),
                ],
                None,
            ),
            (
                vec![
                    ("mod.rs", exported),
                    ("event.rs", "#[derive(Clone)]\npub struct Event;\n"),
                ],
                None,
            ),
        ] {
            let (dir, port) = port(&files);
            assert_eq!(
                port.fact(&Names::parse("posts")).expect("no refusal"),
                expected.map(|(event, from, file): (&str, &str, &str)| FactPort {
                    event: event.to_owned(),
                    from: from.to_owned(),
                    file: dir.path().join(file),
                }),
                "{files:?}"
            );
        }
    }

    #[test]
    fn a_port_s_own_fact_no_listener_can_take_is_refused_by_its_file() {
        for source in [
            "pub struct PostChangedEvent;\n",
            "#[derive(Clone)]\npub struct PostChangedEvent<T>(pub T);\n",
            "#[derive(Clone)]\nstruct PostChangedEvent;\n",
        ] {
            let (dir, port) = port(&[
                ("mod.rs", "mod event;\npub use event::*;\n"),
                ("event.rs", source),
            ]);
            let refused = port.fact(&Names::parse("posts")).expect_err("refused");
            assert!(
                matches!(&refused, CliError::FactUntaken { event, path, .. }
                    if event == "PostChangedEvent" && *path == dir.path().join("event.rs")),
                "{source}: {refused}"
            );
        }
    }

    #[test]
    fn a_port_s_facts_are_named_once_whether_or_not_a_listener_can_take_them() {
        const PUBLISHED: &str = "#[derive(Clone)]\npub struct PostPublishedEvent;\n";
        let event = "mod event;\n";
        let every_shape = format!(
            "{PUBLISHED}pub struct PostDeletedEvent;\n\
             #[derive(Clone)]\nstruct PostHiddenEvent;\n\
             #[derive(Clone)]\npub struct PostMovedEvent<T>(pub T);\n\
             pub struct Event;\npub struct Posting;\n"
        );
        let of_two_builds = format!("#[cfg(unix)]\n{PUBLISHED}#[cfg(not(unix))]\n{PUBLISHED}");
        for (index, file, source, expected) in [
            (
                event,
                "event.rs",
                every_shape.as_str(),
                &[
                    "PostPublishedEvent",
                    "PostDeletedEvent",
                    "PostHiddenEvent",
                    "PostMovedEvent",
                ][..],
            ),
            (
                event,
                "event.rs",
                of_two_builds.as_str(),
                &["PostPublishedEvent"][..],
            ),
            ("mod facts;\n", "facts.rs", PUBLISHED, &[][..]),
        ] {
            let (_dir, port) = port(&[("mod.rs", index), (file, source)]);
            assert_eq!(port.facts(&Names::parse("posts")), expected, "{source}");
        }
    }

    #[test]
    fn an_impl_of_another_trait_is_no_crud_service() {
        let source = file("impl Creatable for S { type Entity = Entity; }\n");
        assert!(crud_impls(&source.items).is_empty());
    }

    #[test]
    fn a_flat_entity_is_a_glob_or_the_name_itself_re_exported() {
        for (index, expected) in [
            ("mod entity;\npub use entity::*;\n", "entity.rs"),
            (
                "mod entities;\npub use entities::comment;\npub use entities::post::*;\n",
                "entities/post.rs",
            ),
            (
                "pub use entities::post::{Entity, Model};\n",
                "entities/post.rs",
            ),
            ("pub use self::entity::*;\n", "entity.rs"),
            (
                "pub use crate::posts::entities::post::*;\n",
                "entities/post.rs",
            ),
        ] {
            assert_eq!(
                flat_entity(&file(index).items, "posts"),
                Some(PathBuf::from(expected)),
                "{index}"
            );
        }
    }

    #[test]
    fn a_folder_re_exporting_modules_alone_has_no_flat_entity() {
        for index in [
            "mod entities;\npub use entities::post;\n",
            "use entities::post::*;\n",
            "pub use service::*;\n",
            "pub use other::entity::*;\n",
            "pub use super::other::entity::Entity;\n",
            "pub use crate::other::entities::post::*;\n",
        ] {
            assert_eq!(flat_entity(&file(index).items, "posts"), None, "{index}");
        }
    }
}
