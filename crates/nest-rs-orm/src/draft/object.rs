//! [`Object`] — what an answer may name, and every way it is named.

use super::names::Name;
use super::rehearsal::Reading;
use super::standing::StandingKey;

/// One thing that stands. In the order they are dropped in: what goes with another comes before it.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Object {
    ForeignKey(Name, String),
    Index(Name, String),
    Column(Name, String),
    Table(Name),
    Label(Name, String),
    Type(Name),
}

impl Object {
    /// The word for what it is.
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Self::ForeignKey(..) => "key",
            Self::Index(..) => "index",
            Self::Column(..) => "column",
            Self::Table(_) => "table",
            Self::Label(..) => "label",
            Self::Type(_) => "type",
        }
    }

    /// What it is called where it is, as a source names it.
    pub(super) fn name(&self) -> &str {
        match self {
            Self::Table(name) | Self::Type(name) => &name.name,
            Self::ForeignKey(_, name)
            | Self::Index(_, name)
            | Self::Column(_, name)
            | Self::Label(_, name) => name,
        }
    }

    pub(super) fn stands(&self, reading: &Reading) -> bool {
        let standing = &reading.standing;
        match self {
            // A view may bear the name.
            Self::Table(name) => standing.taken.contains(name),
            Self::Type(name) => standing.of_type(name).is_some(),
            Self::Label(name, label) => {
                let held = standing.of_type(name);
                held.is_some_and(|held| held.labels.contains(label))
            }
            Self::Column(table, name) => standing.column(table, name).is_some(),
            Self::Index(table, name) => standing.index(table, name).is_some(),
            Self::ForeignKey(table, name) => standing.foreign_key(table, name).is_some(),
        }
    }

    /// What keeps it: each thing whose leaving frees it, and what is said where none leaves.
    pub(super) fn held(&self, reading: &Reading) -> Option<(Vec<Self>, String)> {
        let standing = &reading.standing;
        let said = |of: &Self| of.said(reading);
        if let Self::Type(name) = self {
            let stored = standing.of_type(name)?.stored_in.first()?;
            let column = Self::Column(stored.table.clone(), stored.column.clone());
            let first = said(&column);
            let why = format!("{first} is stored in it. Drop that first: --drop {first}");
            return Some((vec![column, Self::Table(stored.table.clone())], why));
        }
        let (Self::Table(to) | Self::Column(to, _) | Self::Index(to, _)) = self else {
            return None;
        };
        standing.tables.iter().find_map(|from| {
            let own = from.name == *to;
            let holds = |key: &&StandingKey| match self {
                _ if key.to != *to => false,
                Self::Column(_, name) => {
                    key.targets.contains(name) && !(own && key.columns.contains(name))
                }
                Self::Index(_, name) => key.index == *name,
                _ => !own,
            };
            let key = from.foreign_keys.iter().find(holds)?;
            let columns = key.columns.iter();
            let mut first = vec![Self::ForeignKey(from.name.clone(), key.name.clone())];
            first.extend(columns.map(|column| Self::Column(from.name.clone(), column.clone())));
            let (key, column) = (said(&first[0]), first.get(1).map(said).unwrap_or_default());
            first.push(Self::Table(from.name.clone()));
            let why = format!("{column} points at it. Drop that first: --drop {key}");
            Some((first, why))
        })
    }

    /// Each of them.
    fn all(reading: &Reading) -> Vec<Self> {
        let standing = &reading.standing;
        let mut all = Vec::new();
        for table in &standing.tables {
            let of = || table.name.clone();
            all.push(Self::Table(of()));
            let columns = table.columns.iter();
            all.extend(columns.map(|column| Self::Column(of(), column.name.clone())));
            let indexes = table.indexes.iter();
            all.extend(indexes.map(|index| Self::Index(of(), index.name.clone())));
            let keys = table.foreign_keys.iter();
            all.extend(keys.map(|key| Self::ForeignKey(of(), key.name.clone())));
        }
        for one in &standing.types {
            all.push(Self::Type(one.name.clone()));
            let labels = one.labels.iter();
            all.extend(labels.map(|label| Self::Label(one.name.clone(), label.clone())));
        }
        all
    }

    /// The one `word` names, by what it is called or, among those `renamed`, was: `Err` says why it
    /// names none.
    pub(super) fn named(
        reading: &Reading,
        renamed: &[(Self, Self)],
        word: &str,
    ) -> Result<Self, String> {
        let mut named = Self::all(reading);
        named.retain(|one| one.forms(reading, renamed).iter().any(|form| form == word));
        if named.len() > 1
            && let Some(one) = named.iter().find(|one| one.whole() == word)
        {
            return Ok(one.clone());
        }
        match (named.pop(), &named[..]) {
            (None, _) => {
                Err("there is no table, column, index, key, type or label of that name".into())
            }
            (Some(one), []) => Ok(one),
            (Some(last), others) => {
                let whole = others.iter().chain([&last]).map(Self::whole);
                let whole: Vec<_> = whole.collect();
                Err(format!("it names several: {}", whole.join(", ")))
            }
        }
    }

    /// Each word it goes by, and went by.
    fn forms(&self, reading: &Reading, renamed: &[(Self, Self)]) -> Vec<String> {
        let names = reading.names();
        let of = |name: &Name| {
            let was = renamed.iter().filter_map(|(was, is)| match (was, is) {
                (Self::Table(was), Self::Table(is)) | (Self::Type(was), Self::Type(is)) => {
                    (is == name).then_some(was)
                }
                _ => None,
            });
            let called: Vec<_> = [name].into_iter().chain(was).collect();
            let forms = called
                .iter()
                .map(|name| [names.said(name), name.to_string()]);
            forms.flatten().collect::<Vec<_>>()
        };
        let part = |name: &Name, part: &str| {
            let of = of(name).into_iter();
            of.map(|of| format!("{of}.{part}")).collect::<Vec<_>>()
        };
        let mut forms = match self {
            Self::Table(name) | Self::Type(name) => return of(name),
            Self::Column(name, column) => part(name, column),
            Self::Label(name, label) => part(name, label),
            Self::Index(table, name) => {
                let index = table.beside(name);
                vec![names.said(&index), index.to_string()]
            }
            Self::ForeignKey(table, name) => {
                let mut forms = vec![name.clone()];
                forms.extend(part(table, name));
                forms
            }
        };
        let was = renamed.iter().filter(|(_, is)| is == self);
        forms.extend(was.flat_map(|(was, _)| was.forms(reading, &[])));
        forms
    }

    /// As a person says it: the shortest word that finds it.
    pub(super) fn said(&self, reading: &Reading) -> String {
        self.forms(reading, &[]).swap_remove(0)
    }

    fn whole(&self) -> String {
        match self {
            Self::Table(name) | Self::Type(name) => name.to_string(),
            Self::Index(table, name) => table.beside(name).to_string(),
            Self::Column(of, part) | Self::Label(of, part) | Self::ForeignKey(of, part) => {
                format!("{of}.{part}")
            }
        }
    }
}
