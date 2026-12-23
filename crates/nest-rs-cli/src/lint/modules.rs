//! Which file each `mod` below a `src/` leads to, and so which files are a test's: those
//! only a `#[cfg(test)]` leads to.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use syn::ext::IdentExt;
use syn::{Expr, ExprLit, Item, Lit, Meta, MetaNameValue};

use super::evidence::{is_cfg_test, is_test_only};

/// Every file of a `src/`, and every module declared in one of its own.
#[derive(Debug, Default)]
pub(super) struct Modules {
    files: Vec<PathBuf>,
    declared: Vec<Declaration>,
    /// Those of `files` whose `mod`s are unknown: they cannot be read, or do not parse.
    unparsed: Vec<PathBuf>,
}

/// One `mod name;`.
#[derive(Debug)]
struct Declaration {
    /// The file holding it.
    by: PathBuf,
    /// The file it leads to.
    to: PathBuf,
    /// Whether a `#[cfg(test)]` stands over it in `by`.
    gated: bool,
}

impl Modules {
    /// Adds the file at `path` with what it declares, `source` being what it parses to:
    /// none where it cannot be read or does not parse.
    pub(super) fn add(&mut self, path: &Path, source: Option<&syn::File>) {
        let by = canonical(path);
        self.files.push(by.clone());
        let Some(source) = source else {
            self.unparsed.push(by);
            return;
        };
        let own = path.parent().map(Path::to_path_buf).unwrap_or_default();
        // Its modules stand in the folder named for it, or beside it where it owns its
        // folder, as a `mod.rs`, a crate's root and a `#[path]` file do.
        let named = [path.with_extension(""), own.clone()];
        let gated = source.attrs.iter().any(is_cfg_test);
        self.read(&by, &source.items, gated, &[own], &named);
    }

    /// Reads `items`, of the file `by`: a `#[path]` there counts from one of `pathed`, a
    /// bare name from one of `named`, the first that holds the file.
    fn read(
        &mut self,
        by: &Path,
        items: &[Item],
        gated: bool,
        pathed: &[PathBuf],
        named: &[PathBuf],
    ) {
        for item in items {
            let Item::Mod(module) = item else {
                continue;
            };
            let gated = gated || is_test_only(item);
            let at: Vec<PathBuf> = match path_attribute(&module.attrs) {
                Some(path) => pathed.iter().map(|folder| folder.join(&path)).collect(),
                None => {
                    let name = module.ident.unraw().to_string();
                    named.iter().map(|folder| folder.join(&name)).collect()
                }
            };
            if let Some((_, items)) = &module.content {
                self.read(by, items, gated, &at, &at);
                continue;
            }
            let to = at
                .iter()
                .flat_map(|at| [at.clone(), at.with_extension("rs"), at.join("mod.rs")])
                .find(|file| file.is_file());
            if let Some(to) = to {
                self.declared.push(Declaration {
                    by: by.to_path_buf(),
                    to: canonical(&to),
                    gated,
                });
            }
        }
    }

    /// Each file every way to which passes a `#[cfg(test)]`. One no `mod` read leads to is
    /// taken as declared by the nearest file above it whose own `mod`s are unknown.
    pub(super) fn test_only(&self) -> HashSet<&Path> {
        let mut ways: Vec<(&Path, &Path, bool)> = self
            .declared
            .iter()
            .map(|Declaration { by, to, gated }| (by.as_path(), to.as_path(), *gated))
            .collect();
        let led: HashSet<&Path> = ways.iter().map(|(_, to, _)| *to).collect();
        for file in self
            .files
            .iter()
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
