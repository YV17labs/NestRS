//! [`RowJudge`] — what a reply says of a row of the framework's own ORM, read off the rules of the
//! caller it answers and the row itself.

use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, PoisonError};

use nest_rs_database::__private::{Changeset, ColumnName, Entity, EntityInfo, Truth, readable};

use crate::ability::{Ability, RuleSet};
use crate::action::Action;
use crate::judged::{Judged, Reader};

/// Whom the rows of one reply answer, asked once for all of them.
pub struct RowJudge(Reader);

/// What a reply says of one row.
pub struct RowJudgement {
    /// Its columns its caller may read, every one where there is no list.
    columns: Option<Vec<ColumnName>>,
    allowed: bool,
    judged: Judged,
}

impl RowJudge {
    /// Those of a reply built where it is called: the caller whose ability is installed there, or no
    /// one, a job holding none reading every row.
    pub fn installed() -> Self {
        Self(Reader::installed())
    }

    /// What it says of `row`, by the rules for `Read` whatever found it.
    ///
    /// Where the row does not decide them alone, a relation being asked or a text put in an order, it
    /// goes by what the database said, in the unit running here, of a row holding the same in its key
    /// and in the columns they read. Where nothing asked it, the row is withheld.
    pub fn judge<E: Entity>(&self, row: &E) -> RowJudgement {
        let (allowed, asked, columns) = match &self.0 {
            Reader::Caller(ability, _) => {
                let each = ability.sets().map(|set| Verdict::of(set, row));
                let verdict = each.reduce(Verdict::and).unwrap_or_default();
                let asked = verdict.allowed && verdict.open;
                let allowed = verdict.allowed && (!asked || said_readable(ability, row));
                (allowed, asked, verdict.columns)
            }
            Reader::System => (true, false, None),
            Reader::Nobody => (false, false, None),
        };
        RowJudgement {
            columns,
            allowed,
            judged: self.0.proof(allowed, asked),
        }
    }
}

impl RowJudgement {
    /// Whether it says what the field of `entity` whose column is `column` holds: a group, where it
    /// says each of its columns. The key says which row it is, and no grant withholds it.
    pub fn shows(&self, entity: &EntityInfo, column: &str) -> bool {
        self.allowed
            && self.columns.as_ref().is_none_or(|permitted| {
                let columns = entity.columns.iter().map(|column| column.name);
                let mut columns = columns.filter(|name| name.field() == column);
                columns.all(|name| permitted.contains(&name) || entity.is_of_key(name))
            })
    }

    /// The proof the row it builds carries.
    pub fn proof(&self) -> Judged {
        self.judged
    }
}

/// Whether the database said that the caller of `ability` may read `row`.
fn said_readable<E: Entity>(ability: &Ability, row: &E) -> bool {
    readable(ability.id(), row).unwrap_or_else(|| {
        warn_unasked(E::info());
        false
    })
}

/// The entities the line below names already.
static UNASKED: LazyLock<Mutex<HashSet<TypeId>>> = LazyLock::new(Mutex::default);

/// Say that a row of `entity` is withheld for want of having been read for its caller, the first time
/// in this process: a push may withhold many, and its subscriber sees nothing.
fn warn_unasked(entity: &EntityInfo) {
    let mut named = UNASKED.lock().unwrap_or_else(PoisonError::into_inner);
    if named.insert(entity.id) {
        tracing::warn!(
            target: crate::TARGET,
            entity = entity.table.name(),
            action = Action::Read.as_str(),
            hint = "read it by `Repo::scoped(Read)` where it is exposed, under the same ability and \
                    once what makes it theirs is written: nothing asked the database of a row \
                    `unscoped()` or a job read, one pushed, built by hand or changed in a column a \
                    rule reads, one read under a `with_ability` that ended, or for another item of \
                    a stream",
            "access denied — a row not read for its caller, whose rules ask more than it holds",
        );
    }
}

/// What the rules of one set say of a row.
#[derive(Default)]
struct Verdict {
    /// Whether they let their caller read it, those it does not decide alone being taken as they
    /// would have to be.
    allowed: bool,
    /// Whether one of these may say otherwise.
    open: bool,
    columns: Option<Vec<ColumnName>>,
}

impl Verdict {
    /// What `set` says of `row`, whose columns are read as its rules ask for them.
    fn of<E: Entity>(set: &RuleSet, row: &E) -> Self {
        let read = RefCell::new(Changeset::default());
        let held = |name: ColumnName| {
            let mut read = read.borrow_mut();
            if !read.gives(name) {
                row.hold(name.field(), &mut read);
            }
            read.held(name).cloned()
        };
        // What the grants it meets give together.
        let mut met: Option<Option<Vec<ColumnName>>> = None;
        // What those left open agree on.
        let mut open: Option<Option<Vec<ColumnName>>> = None;
        let (mut denied, mut open_denial) = (false, false);
        for rule in set.rows.of(Action::Read, E::info().id) {
            // Nothing is left for a grant to give.
            if !rule.inverted && matches!(met, Some(None)) {
                continue;
            }
            let asked = [&rule.when, &rule.from];
            let is = Truth::all(asked.into_iter().map(|asked| asked.decide(&held)));
            match (is, rule.inverted) {
                // `NOT NULL` is a null, so a filter drops the row its denial leaves unknown.
                (Truth::True | Truth::Unknown, true) => denied = true,
                (Truth::Undecidable, true) => open_denial = true,
                (Truth::True, false) => {
                    met = Some(match (met, &rule.columns) {
                        (None, given) => given.clone(),
                        (Some(Some(met)), Some(given)) => Some([met, given.clone()].concat()),
                        _ => None,
                    });
                }
                (Truth::Undecidable, false) => open = Some(both(open.flatten(), &rule.columns)),
                (Truth::False, _) | (Truth::Unknown, false) => {}
            }
        }
        Self {
            allowed: !denied && (met.is_some() || open.is_some()),
            open: open_denial || met.is_none(),
            // Where it meets no grant surely, one of those left open is the one it meets.
            columns: met.or(open).flatten(),
        }
    }

    /// What two sets say together: each is a policy the row is held to.
    fn and(self, other: Self) -> Self {
        Self {
            allowed: self.allowed && other.allowed,
            open: self.open || other.open,
            columns: both(self.columns, &other.columns),
        }
    }
}

/// The columns two lists both name, one that is not there naming each.
fn both(one: Option<Vec<ColumnName>>, other: &Option<Vec<ColumnName>>) -> Option<Vec<ColumnName>> {
    match (one, other) {
        (Some(mut one), Some(other)) => {
            one.retain(|name| other.contains(name));
            Some(one)
        }
        (None, other) => other.clone(),
        (one, None) => one,
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use nest_rs_core::__private::{as_pushed, for_others};
    use nest_rs_database::__private::{BelongsTo, with_job_executor, with_request_executor};
    use nest_rs_orm_macros::{column_group, entity};
    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::ability::Ability;
    use crate::action::{Manage, Read, Update};
    use crate::builder::AbilityBuilder;
    use crate::context::install_ability;
    use crate::judged::{ExposedColumns, Refused};
    use crate::row_rules::RowRules;
    use crate::testing::Handle;

    #[entity]
    struct Shelf {
        id: i64,
        open: bool,
    }

    #[column_group]
    struct Size {
        width: i32,
        depth: Option<i32>,
    }

    #[entity]
    struct Widget {
        id: i64,
        #[column(tenant)]
        org_id: i64,
        note: String,
        price: Option<i64>,
        size: Size,
        shelf_id: i64,
        shelf: BelongsTo<Shelf>,
    }

    inventory::submit! {
        ExposedColumns { entity: TypeId::of::<Widget>(), answered: &["note", "size"] }
    }

    fn row(org_id: i64) -> Widget {
        Widget {
            id: 1,
            org_id,
            note: "kept".into(),
            price: None,
            size: Size {
                width: 3,
                depth: None,
            },
            shelf_id: 9,
        }
    }

    fn built(rules: impl FnOnce(&mut RowRules<'_>)) -> AbilityBuilder {
        let mut builder = AbilityBuilder::new();
        rules(&mut RowRules::of(&mut builder));
        builder
    }

    fn ability(rules: impl FnOnce(&mut RowRules<'_>)) -> Arc<Ability> {
        Arc::new(built(rules).build().expect("rules as they are meant"))
    }

    /// The columns of a row a reply shows its caller, the row being withheld where none is.
    fn shown(judgement: &RowJudgement) -> Vec<&'static str> {
        let columns = ["id", "org_id", "note", "price", "size", "shelf_id"];
        let shows = |column: &&str| judgement.shows(Widget::info(), column);
        columns.into_iter().filter(shows).collect()
    }

    const EVERY: [&str; 6] = ["id", "org_id", "note", "price", "size", "shelf_id"];

    fn judged_here(row: &Widget) -> RowJudgement {
        RowJudge::installed().judge(row)
    }

    /// What a reply under `rules` shows of a row of the org 7, read then pushed.
    async fn under(rules: impl FnOnce(&mut RowRules<'_>)) -> [Vec<&'static str>; 2] {
        under_all(ability(rules)).await
    }

    async fn under_all(ability: Arc<Ability>) -> [Vec<&'static str>; 2] {
        install_ability(ability, async {
            let pushed = as_pushed(|| judged_here(&row(7)));
            [judged_here(&row(7)), pushed].each_ref().map(shown)
        })
        .await
    }

    #[tokio::test]
    async fn a_row_is_judged_by_the_ability_installed_where_it_is_built() {
        let narrowed = ability(|rules| {
            let columns = (Widget::note, Widget::size);
            drop(rules.tenant(7).can(Read, Widget).fields(columns));
        });
        let judged = install_ability(narrowed, async {
            let judgement = judged_here(&row(7));
            assert_eq!(
                shown(&judgement),
                ["id", "note", "size"],
                "the key beside them"
            );
            assert_eq!(judgement.proof().answers(), Ok(()));
            judgement.proof()
        })
        .await;
        assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
        assert!(!judged.withheld());
    }

    #[tokio::test]
    async fn a_row_no_grant_admits_is_withheld_whole() {
        let of_eight = ability(|rules| drop(rules.tenant(8).can(Read, Widget)));
        install_ability(of_eight, async {
            let judgement = judged_here(&row(7));
            assert_eq!(shown(&judgement), [""; 0]);
            assert_eq!(judgement.proof().answers(), Err(Refused::Withheld));
            assert!(judgement.proof().withheld());
        })
        .await;
    }

    #[tokio::test]
    async fn another_ability_of_the_same_rules_is_another_caller() {
        let reads = || ability(|rules| drop(rules.can(Read, Widget)));
        let judged = install_ability(reads(), async { judged_here(&row(7)).proof() }).await;
        install_ability(reads(), async move {
            assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
        })
        .await;
    }

    #[tokio::test]
    async fn a_job_reads_every_column_and_answers_inside_a_job_and_on_a_push_alone() {
        let judged = with_job_executor(Arc::new(Handle), async {
            let judgement = judged_here(&row(7));
            assert_eq!(shown(&judgement), EVERY);
            judgement.proof()
        })
        .await;
        let in_a_job = with_job_executor(Arc::new(Handle), async { judged.answers() }).await;
        assert_eq!(in_a_job, Ok(()));
        assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
        let in_a_request =
            with_request_executor(Arc::new(Handle), async { judged.answers() }).await;
        assert_eq!(in_a_request, Err(Refused::JudgedForAnother));
        assert_eq!(for_others(|| judged.answers()), Ok(()));
        let caller = ability(|rules| drop(rules.can(Read, Widget)));
        install_ability(caller, async move {
            assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
        })
        .await;
    }

    #[tokio::test]
    async fn where_nothing_judges_the_row_answers_no_one() {
        let judgement = judged_here(&row(7));
        assert_eq!(shown(&judgement), [""; 0]);
        assert!(!judgement.proof().withheld(), "no grant refused it");
        let in_a_request = with_request_executor(Arc::new(Handle), async {
            judged_here(&row(7)).proof().answers()
        });
        assert_eq!(in_a_request.await, Err(Refused::JudgedByNothing));
        assert_eq!(judgement.proof().answers(), Err(Refused::JudgedByNothing));
    }

    #[tokio::test]
    async fn a_callers_row_pushed_to_other_connections_refuses() {
        let reads = ability(|rules| drop(rules.can(Read, Widget)));
        install_ability(reads, async {
            let judged = judged_here(&row(7)).proof();
            assert_eq!(judged.answers(), Ok(()));
            let to_others = for_others(|| judged.answers());
            assert_eq!(to_others, Err(Refused::PushedToOthers));
        })
        .await;
    }

    #[tokio::test]
    async fn the_columns_of_the_grants_it_meets_add_up() {
        let read = under(|rules| {
            let mut org = rules.tenant(7);
            drop(org.can(Read, Widget).fields((Widget::note, Widget::size)));
            drop(org.can(Manage, Widget).when(Widget::id.eq(1)).fields((
                Widget::price,
                Widget::note,
                Widget::size,
            )));
            let mut other = rules.tenant(8);
            drop(other.can(Read, Widget));
        });
        let both = ["id", "note", "price", "size"];
        assert_eq!(read.await, [both, both]);
        // A grant for another action gives nothing.
        let updates = under(|rules| drop(rules.tenant(7).can(Update, Widget)));
        assert_eq!(updates.await, [[""; 0], [""; 0]]);
    }

    #[tokio::test]
    async fn a_group_is_shown_where_each_of_its_columns_is() {
        const DEPTH_ALONE: [&str; 1] = ["id"];
        let judgement = RowJudgement {
            columns: Some(vec![Widget::info().columns[5].name]),
            ..with_job_executor(Arc::new(Handle), async { judged_here(&row(7)) }).await
        };
        assert_eq!(judgement.columns, Some(vec![ColumnName::new("size_depth")]));
        assert_eq!(shown(&judgement), DEPTH_ALONE);
    }

    #[tokio::test]
    async fn a_denial_met_withholds_the_row_a_null_it_compares_too() {
        for denies in [
            Widget::id.eq(1),
            Widget::price.eq(3),
            Widget::price.is_null(),
        ] {
            let read = under(|rules| {
                rules.can(Read, Widget);
                rules.cannot(Read, Widget).when(denies);
            });
            assert_eq!(read.await, [[""; 0], [""; 0]]);
        }
        let read = under(|rules| {
            rules.can(Read, Widget);
            rules.cannot(Read, Widget).when(Widget::id.eq(2));
        });
        assert_eq!(read.await, [EVERY, EVERY]);
    }

    #[tokio::test]
    async fn two_policies_show_what_each_shows_alone() {
        let one = ability(|rules| {
            let columns = (Widget::note, Widget::size, Widget::price);
            drop(rules.can(Read, Widget).fields(columns));
        });
        let other = |org: i64| {
            ability(move |rules| {
                let columns = (Widget::note, Widget::size, Widget::shelf_id);
                drop(rules.tenant(org).can(Read, Widget).fields(columns));
            })
        };
        let shared = ["id", "note", "size"];
        assert_eq!(
            under_all(one.narrowed_to(&other(7))).await,
            [shared, shared]
        );
        assert_eq!(
            under_all(one.narrowed_to(&other(8))).await,
            [[""; 0], [""; 0]]
        );
    }

    /// It says nothing of its shelf, and nothing here asked the database of it. What it is where one
    /// did is the ORM's own suite's to hold.
    #[tokio::test]
    async fn a_row_nothing_read_is_shown_by_the_rules_it_decides_alone() {
        let open = || Widget::shelf.has(Shelf::open.eq(true));
        let logs = LogCapture::install();
        // Of another org, no read was missing for it.
        let read = under(|rules| drop(rules.tenant(8).can(Read, Widget)));
        assert_eq!(read.await, [[""; 0], [""; 0]]);
        assert!(logs.events_at(tracing::Level::WARN).is_empty());
        let read = under(|rules| drop(rules.can(Read, Widget).when(open())));
        assert_eq!(read.await, [[""; 0], [""; 0]]);
        let read = under(|rules| {
            rules.can(Read, Widget);
            rules.cannot(Read, Widget).when(open());
        });
        assert_eq!(read.await, [[""; 0], [""; 0]]);
        // Beside one met, another it does not decide adds nothing it is not sure of.
        let read = under(|rules| {
            let columns = (Widget::note, Widget::size);
            drop(rules.tenant(7).can(Read, Widget).fields(columns));
            drop(rules.can(Read, Widget).when(open()));
        });
        let sure = ["id", "note", "size"];
        assert_eq!(read.await, [sure, sure]);

        let said =
            "access denied — a row not read for its caller, whose rules ask more than it holds";
        let warned = logs.expect_one(crate::TARGET, said);
        assert_eq!(warned.level, "warn");
        for (field, named) in [("entity", "widget"), ("action", "read")] {
            assert_eq!(warned.field(field).as_deref(), Some(named), "{field}");
        }
    }

    #[tokio::test]
    async fn the_line_of_a_row_withheld_says_how_it_is_shown_where_a_read_would_show_it() {
        let open = || Widget::shelf.has(Shelf::open.eq(true));
        let by_its_shelf = ability(|rules| drop(rules.can(Read, Widget).when(open())));
        let of_eight = ability(|rules| drop(rules.tenant(8).can(Read, Widget).when(open())));
        for (ability, hints) in [(by_its_shelf, true), (of_eight, false)] {
            let logs = LogCapture::install();
            let refused = install_ability(ability, async {
                judged_here(&row(7)).proof().serialize_check("widget")
            });
            assert_eq!(refused.await, Err(Refused::Withheld));
            let said = "a reply's row is withheld from its caller";
            let line = logs.expect_one(crate::TARGET, said);
            assert_eq!(line.field("reason").as_deref(), Some("row_not_granted"));
            let hint = line.field("hint").unwrap_or_default();
            assert_eq!(hint.contains("`Repo::scoped(Read)`"), hints, "{hint}");
        }
    }

    #[test]
    fn a_grant_withholding_what_no_reply_answers_null_is_refused_as_it_is_built() {
        for (rules, says) in [
            (
                built(|rules| drop(rules.can(Read, Widget).fields(Widget::size))),
                "the grant for `Read` on `Widget` withholds `note` in `.fields`, which a reply \
                 cannot answer null — declare the column `#[expose(nullable)]` on `note`, or name \
                 it in `.fields`",
            ),
            (
                built(|rules| {
                    let columns = (Widget::note, Widget::size.width);
                    drop(rules.can((Update, Manage), Widget).fields(columns));
                }),
                "the grant for `Manage` on `Widget` withholds `size` in `.fields`, which a reply \
                 cannot answer null — declare the column `#[expose(nullable)]` on `size`, or name \
                 it in `.fields`",
            ),
        ] {
            let refused = rules
                .build()
                .map(drop)
                .expect_err("a rule no reply answers");
            assert_eq!(
                refused.to_string(),
                format!("malformed authorization rule: {says}")
            );
        }
        // What a write may set says nothing of a reply.
        built(|rules| drop(rules.can(Update, Widget).fields(Widget::note)))
            .build()
            .expect("a grant to write one column");
    }
}
