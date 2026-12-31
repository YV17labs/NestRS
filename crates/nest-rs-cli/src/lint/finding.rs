use std::fmt;
use std::path::PathBuf;

/// One name that does not lead to its file, one file that leads to no name, or one
/// path that climbs too far.
///
/// Carries the halves rather than a rendered sentence, so a caller never
/// parses English.
#[derive(Debug)]
pub struct Finding {
    /// The offending file, relative to the root the scan was given.
    pub path: PathBuf,
    /// What it breaks.
    pub breach: Breach,
}

/// What a file breaks: the naming law, or the one level a path climbs at most.
#[derive(Debug)]
pub enum Breach {
    /// A vocabulary file whose stem reaches nothing it declares.
    Slot {
        /// Every type the file declares, in source order.
        declared: Vec<String>,
    },
    /// A role's file declaring types, and none of that role.
    Vacant {
        /// The word such a type ends in.
        role: &'static str,
        /// Every type the file declares, in source order.
        declared: Vec<String>,
    },
    /// A type whose name and file do not lead to each other.
    Name {
        /// The type, as declared.
        name: String,
        /// Its file, below `src/`.
        below: String,
        /// What its name or its file says wrong.
        fact: Fact,
        /// The name and the file that lead to each other.
        home: Home,
        /// Another such pair, where the type may as well be meant for it.
        second: Option<Box<Second>>,
    },
    /// A path climbing two levels or more.
    Climb {
        /// The line it opens on, counted from one.
        line: usize,
        /// How many levels it climbs, those opening the group it stands in included.
        levels: usize,
        /// The path whole, its `self::` included: what opens the group it stands in before
        /// it, a group it ends on shown as `{…}`.
        written: String,
        /// The same path from the crate's root.
        rooted: String,
        /// Whether it stands in a `self::{…}` or `super::{…}` group, where no `crate::` path
        /// does.
        grouped: bool,
    },
}

/// A name, and the file it leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    /// The type's name.
    pub name: String,
    /// Its file, below `src/`.
    pub path: String,
    /// What holds that name already in the file the type stands in, if anything.
    pub holder: Option<Holder>,
}

impl Home {
    pub(super) fn new(name: String, path: String) -> Self {
        Self {
            name,
            path,
            holder: None,
        }
    }
}

/// What holds, in a type's file, the name a remedy gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// Another type: the one declaring it, or the one an earlier remedy gives it.
    Type,
    /// An import, by the path to write in full at each of its uses: as the file spells it,
    /// from the crate's root where it climbs two levels or more.
    Import(String),
}

/// The second remedy of a breach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Second {
    /// The name and the file it gives.
    pub home: Home,
    /// Whether that file stands in a module written for it.
    pub own_module: bool,
}

/// The first thing a type's name or file says wrong, read in the order word,
/// file, edge, module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fact {
    /// Its last word is not its role's.
    NotItsRole {
        /// What gives it its role, e.g. ``carries `#[gateway]` ``.
        mark: String,
        /// The role's word.
        role: &'static str,
    },
    /// It stands in a file that is not its role's.
    Misfiled {
        /// The file, with the folder that gives it a meaning.
        shown: String,
    },
    /// An argument's pipe outside `pipes/`.
    ArgumentPipeMisfiled {
        /// The file, with the folder that gives it a meaning.
        shown: String,
    },
    /// An argument's pipe whose name says so.
    SaysPipe,
    /// A struct nested in a config, named as a config.
    NestedConfig,
    /// A role one edge alone has, under another or under none.
    AnotherEdge {
        /// The edge's folder it stands in, if any.
        stands: Option<&'static str>,
        /// The edge's folder it belongs in.
        edge: &'static str,
        /// The role, with its verb.
        noun: &'static str,
    },
    /// A role one edge alone has, saying that edge.
    EdgeTwice {
        /// The edge's folder.
        edge: &'static str,
        /// The role, with its verb.
        noun: &'static str,
    },
    /// What crosses a boundary, under an edge.
    NotAtThePort {
        /// The edge's folder it stands in.
        edge: &'static str,
        /// The role, with its article.
        noun: &'static str,
    },
    /// A role any edge may hold, under one its name does not say.
    EdgeUnsaid {
        /// The edge's folder it stands in.
        edge: &'static str,
        /// The role, with its article.
        noun: &'static str,
    },
    /// A name saying an edge it does not stand in.
    EdgeElsewhere {
        /// The edge's word, as the name says it.
        word: &'static str,
        /// That edge's folder.
        edge: &'static str,
    },
    /// A file in a role's plural folder, not named for its type.
    RepeatsItsFolder {
        /// The file, with its folder.
        shown: String,
    },
    /// Its first word is its module's, and it says more.
    MoreThanItsModule {
        /// Whether a sibling in its file would have justified the rest.
        alone: bool,
        /// Whether the first remedy is another file.
        moves: bool,
    },
    /// Its first word is no module's of its.
    NotItsModule {
        /// The module's word.
        word: String,
        /// Whether the first remedy is a file for that word.
        moves: bool,
    },
}

const LAST_WORD: &str = "a name's last word is its file";
const FIRST_WORD: &str = "a name's first word is its module";
const NOTHING_MORE: &str = "a name holds what it takes, and nothing more";
const OF_ITS_OWN: &str = "a word of its own takes a file of its own";

impl Finding {
    /// The file's own stem, which is where the rule reads it from, so it is not
    /// carried a second time as a field.
    pub fn stem(&self) -> std::borrow::Cow<'_, str> {
        self.path.file_stem().unwrap_or_default().to_string_lossy()
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())?;
        if let Breach::Climb { line, .. } = &self.breach {
            write!(f, ":{line}")?;
        }
        f.write_str("\n    ")?;
        match &self.breach {
            Breach::Slot { declared } => write!(
                f,
                "`{}` reaches none of `{}`\n    \
                 name the file from the type, or split it — a stem that reaches nothing \
                 is a slot, and a slot fills",
                self.stem(),
                declared.join("`, `"),
            ),
            Breach::Vacant { role, declared } => write!(
                f,
                "`{}.rs` declares `{}`, and no type ending in `{role}`\n    \
                 name the file for what it declares, or the type for its role",
                self.stem(),
                declared.join("`, `"),
            ),
            Breach::Name {
                name,
                below,
                fact,
                home,
                second,
            } => {
                write!(f, "`{name}` {fact}\n    ")?;
                write_remedy(f, name, below, home, second.as_deref())?;
                match fact.clause() {
                    Some(clause) => write!(f, " — {clause}"),
                    None => Ok(()),
                }
            }
            Breach::Climb {
                levels,
                written,
                rooted,
                grouped,
                ..
            } => {
                let apart = if *grouped {
                    " in a `use` of its own"
                } else {
                    ""
                };
                write!(
                    f,
                    "`{written}` climbs {levels} levels\n    \
                     write `{rooted}`{apart} — a path climbs one level at most",
                )
            }
        }
    }
}

fn write_remedy(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    below: &str,
    home: &Home,
    second: Option<&Second>,
) -> fmt::Result {
    let (renames, moves) = (home.name != name, home.path != below);
    match (renames, moves) {
        (true, true) => write!(f, "name it `{}` in `{}`", home.name, home.path)?,
        (true, false) => write!(f, "name it `{}`", home.name)?,
        (false, _) => write!(f, "move it to `{}`", home.path)?,
    }
    write_holder(f, home)?;
    let Some(Second { home, own_module }) = second else {
        return Ok(());
    };
    let Home {
        name: other, path, ..
    } = home;
    match (*own_module, other == name, path == below) {
        (true, true, _) => write!(f, ", or move it to a module of its own, `{path}`")?,
        (true, false, _) => write!(f, ", or name it `{other}` in a module of its own, `{path}`")?,
        (false, true, _) => write!(f, ", or move it to `{path}`")?,
        (false, false, false) => write!(f, ", or name it `{other}` in `{path}`")?,
        (false, false, true) if renames && moves => write!(f, ", or `{other}` here")?,
        (false, false, true) => write!(f, ", or name it `{other}`")?,
    }
    write_holder(f, home)
}

/// What taking the name asks beside it, where the type's file holds it already.
fn write_holder(f: &mut fmt::Formatter<'_>, home: &Home) -> fmt::Result {
    match &home.holder {
        Some(Holder::Type) => f.write_str(
            ", a name another type of this file takes: merge the two, or tell them apart",
        ),
        Some(Holder::Import(path)) => write!(
            f,
            ", the file's import of that name written in full at each use (`{path}`)"
        ),
        None => Ok(()),
    }
}

impl Fact {
    /// The clause of the law that refuses it, `None` where the fact says it.
    fn clause(&self) -> Option<String> {
        let clause = match self {
            Self::NotItsRole { .. } | Self::Misfiled { .. } => LAST_WORD,
            Self::ArgumentPipeMisfiled { .. } => {
                "an argument's or a field's pipe takes a file of its own in `pipes/`"
            }
            Self::SaysPipe => return None,
            Self::NestedConfig => "a struct nested in a config is vocabulary",
            Self::AnotherEdge { edge, noun, .. } | Self::EdgeTwice { edge, noun } => {
                return Some(format!("{noun} the `{edge}` edge's alone"));
            }
            Self::NotAtThePort { noun, .. } => return Some(format!("{noun} lives at the port")),
            Self::EdgeUnsaid { noun, .. } => {
                return Some(format!("any edge may hold {noun}, so its name says which"));
            }
            Self::EdgeElsewhere { .. } => "a name says the edge it stands in",
            Self::RepeatsItsFolder { .. } => "the folder says the rest",
            Self::MoreThanItsModule { alone: true, .. }
            | Self::MoreThanItsModule { moves: false, .. } => NOTHING_MORE,
            Self::MoreThanItsModule { .. } | Self::NotItsModule { moves: true, .. } => OF_ITS_OWN,
            Self::NotItsModule { .. } => FIRST_WORD,
        };
        Some(clause.to_owned())
    }
}

/// What is said of the type, its name aside.
impl fmt::Display for Fact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotItsRole { mark, role } => write!(f, "{mark} and does not end in `{role}`"),
            Self::Misfiled { shown }
            | Self::ArgumentPipeMisfiled { shown }
            | Self::RepeatsItsFolder { shown } => write!(f, "stands in `{shown}`"),
            Self::SaysPipe => f.write_str(
                "is an argument's or a field's pipe, which `Piped<…>` and `#[pipe(…)]` already say",
            ),
            Self::NestedConfig => f.write_str("ends in `Config` and carries no `#[config]`"),
            Self::AnotherEdge {
                stands: Some(edge), ..
            }
            | Self::NotAtThePort { edge, .. } => write!(f, "stands in `{edge}/`"),
            Self::AnotherEdge {
                stands: None, edge, ..
            } => write!(f, "stands in no `{edge}/`"),
            Self::EdgeTwice { .. } => f.write_str("says its edge twice"),
            Self::EdgeUnsaid { edge, .. } => {
                write!(f, "stands in `{edge}/` and does not say so")
            }
            Self::EdgeElsewhere { word, edge } => {
                write!(f, "says `{word}` and stands in no `{edge}/`")
            }
            Self::MoreThanItsModule { alone, .. } => {
                f.write_str("says more than its module")?;
                if *alone {
                    f.write_str(" and stands alone in its file")?;
                }
                Ok(())
            }
            Self::NotItsModule { word, .. } => {
                write!(f, "does not open with `{word}`, its module's word")
            }
        }
    }
}
