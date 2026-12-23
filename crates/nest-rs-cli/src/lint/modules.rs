//! Which file each `mod` below a `src/` leads to, and so which files are a test's, those
//! only a `#[cfg(test)]` leads to, and which module each other one is.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use syn::ext::IdentExt;
use syn::{Expr, ExprLit, Item, Lit, Meta, MetaNameValue};

use super::evidence::{is_cfg_test, is_test_only};

/// Every file of a `src/`, and every module declared in one of its own.
#[derive(Debug, Default)]
pub(super) struct Modules {
    /// Each with the module its folder makes of it.
    files: HashMap<PathBuf, Vec<String>>,
    declared: Vec<Declaration>,
    /// Those of `files` whose `mod`s are unknown: they cannot be read, or do not parse.
    unparsed: Vec<PathBuf>,
}

/// One `mod name;`.
#[derive(Debug)]
struct Declaration {
    /// The module it declares, below the one `by` is.
    module: Vec<String>,
    /// Whether a `#[path]` leads to it, or to the folder it stands in.
    moved: bool,
    /// The file holding it.
    by: PathBuf,
    /// The file it leads to.
    to: PathBuf,
    /// Whether a `#[cfg(test)]` stands over it in `by`.
    gated: bool,
}

/// Where the `mod`s of a file, or of an inline module of it, stand.
struct Block {
    /// The inline modules holding them, from the file's own.
    module: Vec<String>,
    gated: bool,
    /// Whether a `#[path]` names the folder of one of those.
    moved: bool,
    /// The folders a `#[path]` counts from, the first that holds the file.
    pathed: Vec<PathBuf>,
    /// The folders a bare name counts from, the first that holds the file.
    named: Vec<PathBuf>,
}

impl Modules {
    /// Adds the file at `path`, which its folder makes `module`, with what it declares:
    /// `source` is what it parses to, none where it cannot be read or does not parse.
    pub(super) fn add(&mut self, path: &Path, module: Vec<String>, source: Option<&syn::File>) {
        let by = canonical(path);
        self.files.insert(by.clone(), module);
        let Some(source) = source else {
            self.unparsed.push(by);
            return;
        };
        let own = path.parent().map(Path::to_path_buf).unwrap_or_default();
        // Its modules stand in the folder named for it, or beside it where it owns its
        // folder, as a `mod.rs`, a crate's root and a `#[path]` file do.
        let named = vec![path.with_extension(""), own.clone()];
        let block = Block {
            module: Vec::new(),
            gated: source.attrs.iter().any(is_cfg_test),
            moved: false,
            pathed: vec![own],
            named,
        };
        self.read(&by, &source.items, &block);
    }

    /// Reads `items`, which stand in `block` of the file `by`.
    fn read(&mut self, by: &Path, items: &[Item], block: &Block) {
        for item in items {
            let Item::Mod(module) = item else {
                continue;
            };
            let name = module.ident.unraw().to_string();
            let path = path_attribute(&module.attrs);
            let at: Vec<PathBuf> = match &path {
                Some(path) => block.pathed.iter().map(|at| at.join(path)).collect(),
                None => block.named.iter().map(|at| at.join(&name)).collect(),
            };
            let gated = block.gated || is_test_only(item);
            let moved = block.moved || path.is_some();
            let mut declared = block.module.clone();
            declared.push(name);
            if let Some((_, items)) = &module.content {
                let block = Block {
                    module: declared,
                    gated,
                    moved,
                    pathed: at.clone(),
                    named: at,
                };
                self.read(by, items, &block);
                continue;
            }
            let to = at
                .iter()
                .flat_map(|at| [at.clone(), at.with_extension("rs"), at.join("mod.rs")])
                .find(|file| file.is_file());
            if let Some(to) = to {
                self.declared.push(Declaration {
                    module: declared,
                    moved,
                    by: by.to_path_buf(),
                    to: canonical(&to),
                    gated,
                });
            }
        }
    }

    /// What of these a build reads.
    pub(super) fn built(&self) -> Built<'_> {
        let test_only = self.test_only();
        let mut ways: HashMap<&Path, Vec<&Declaration>> = HashMap::new();
        for way in &self.declared {
            if !way.gated && !test_only.contains(way.by.as_path()) {
                ways.entry(&way.to).or_default().push(way);
            }
        }
        Built {
            files: &self.files,
            test_only,
            ways,
        }
    }

    /// Each file every way to which passes a `#[cfg(test)]`. One no `mod` read leads to is
    /// taken as declared by the nearest file above it whose own `mod`s are unknown.
    fn test_only(&self) -> HashSet<&Path> {
        let mut ways: Vec<(&Path, &Path, bool)> = self
            .declared
            .iter()
            .map(|way| (way.by.as_path(), way.to.as_path(), way.gated))
            .collect();
        let led: HashSet<&Path> = ways.iter().map(|(_, to, _)| *to).collect();
        for file in self
            .files
            .keys()
            .filter(|file| !led.contains(file.as_path()))
        {
            let above = self
                .unparsed
                .iter()
                .filter(|by| *by != file && file.starts_with(children(by)))
                .max_by_key(|by| children(by).components().count());
            ways.extend(above.map(|by| (by.as_path(), file.as_path(), false)));
        }

        let mut held: HashSet<&Path> = ways.iter().map(|(_, to, _)| *to).collect();
        loop {
            let before = held.len();
            for (by, to, gated) in &ways {
                if !gated && !held.contains(by) {
                    held.remove(to);
                }
            }
            if held.len() == before {
                return held;
            }
        }
    }
}

/// What a build reads of the [`Modules`] of a `src/`: every file but a test's.
pub(super) struct Built<'a> {
    files: &'a HashMap<PathBuf, Vec<String>>,
    test_only: HashSet<&'a Path>,
    /// The declarations leading to each file, none a test's.
    ways: HashMap<&'a Path, Vec<&'a Declaration>>,
}

impl Built<'_> {
    /// The module `file` is, from its crate's root; `None` for a test's. `by_folder` is the
    /// one its folder makes of it, which only a `#[path]` leading to it, or to a file above
    /// it, says otherwise.
    pub(super) fn module(&self, file: &Path, by_folder: Vec<String>) -> Option<Vec<String>> {
        (!self.test_only.contains(file)).then(|| self.said(file, by_folder, &[]))
    }

    /// [`Self::module`] of a file that is no test's, which led here through `below`.
    fn said(&self, file: &Path, by_folder: Vec<String>, below: &[&Path]) -> Vec<String> {
        let below = [below, &[file]].concat();
        let said: Vec<Vec<String>> = self
            .ways
            .get(file)
            .into_iter()
            .flatten()
            .filter(|way| !below.contains(&way.by.as_path()))
            .map(|way| {
                let above = self.files.get(&way.by).cloned().unwrap_or_default();
                let mut module = self.said(&way.by, above.clone(), &below);
                if !way.moved && module == above {
                    return by_folder.clone();
                }
                module.extend_from_slice(&way.module);
                module
            })
            .collect();
        if said.contains(&by_folder) {
            return by_folder;
        }
        said.into_iter().min().unwrap_or(by_folder)
    }
}

/// `path`, resolved where it exists, so two spellings of one file are one.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The folder the modules `file` declares stand in: its own for a `mod.rs`, else the one
/// named for it.
fn children(file: &Path) -> PathBuf {
    if file.ends_with("mod.rs") {
        file.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        file.with_extension("")
    }
}

/// The file a `#[path = "…"]` names, relative to where it is resolved.
pub(crate) fn path_attribute(attributes: &[syn::Attribute]) -> Option<PathBuf> {
    attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("path"))
        .find_map(|attribute| match &attribute.meta {
            Meta::NameValue(MetaNameValue {
                value:
                    Expr::Lit(ExprLit {
                        lit: Lit::Str(path),
                        ..
                    }),
                ..
            }) => Some(PathBuf::from(path.value())),
            _ => None,
        })
}
