//! A wire row judged where `#[expose]`'s conversion builds it: the ability installed
//! there decides which rows and which columns the caller may read, a withheld column
//! is never in the row, and the row names who judged it, so it answers no one else.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, LazyLock};

use nest_rs_core::__private::{
    AnswerRefusal, Audience, RefusedAnswer, Site, WireRow, audience, refuse_answer,
};
use nest_rs_core::{Handler, ServedAddress};
use nest_rs_database::__private::{AskedRow, readable_rows};
use nest_rs_database::{ExecutorScope, current_executor_scope};
use sea_orm::{EntityTrait, IdenStatic, Iterable, ModelTrait, PrimaryKeyToColumn, Value};

#[cfg(feature = "orm")]
use nest_rs_database::__private::{ColumnName, EntityInfo};

use crate::ability::{FieldSet, Provenance};
use crate::predicate::nothing_invented;
use crate::{Ability, Action};

/// Who judged a row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Judge {
    /// The ability installed where the row was built, by its id.
    Ability(u64),
    /// System work, a job holding no ability: every exposed column, for no caller.
    System,
    /// Nothing: a unit holding no ability outside a job, or no unit at all.
    Nobody,
}

/// Whom the rows built where it is read answer, and so what judges them.
pub(crate) enum Reader {
    /// The caller of the ability installed there: a row a read under it admitted, or a push.
    Caller(Arc<Ability>, Provenance),
    /// A job holding no ability.
    System,
    /// No one: a unit holding no ability outside a job, or no unit at all.
    Nobody,
}

impl Reader {
    pub(crate) fn installed() -> Self {
        match crate::context::installed() {
            Some(ability) if nest_rs_core::__private::is_pushed() => {
                Self::Caller(ability, Provenance::Pushed)
            }
            Some(ability) => Self::Caller(ability, Provenance::Loaded),
            None if current_executor_scope() == Some(ExecutorScope::Job) => Self::System,
            None => Self::Nobody,
        }
    }

    /// The proof a row it was judged for carries, `allowed` saying what its caller's grants do, and
    /// `asked` whether that is the database's to say.
    pub(crate) fn proof(&self, allowed: bool, asked: bool) -> Judged {
        let judge = match self {
            Self::Caller(ability, _) => Judge::Ability(ability.id()),
            Self::System => Judge::System,
            Self::Nobody => Judge::Nobody,
        };
        Judged {
            judge,
            refused: !allowed,
            asked,
        }
    }
}

/// What every wire row `#[expose]` builds carries: who judged it, and whether the
/// caller may read it at all. No public constructor, so a struct literal cannot
/// build a wire row a judgement did not.
#[derive(Clone, Copy)]
pub struct Judged {
    judge: Judge,
    refused: bool,
    asked: bool,
}

impl fmt::Debug for Judged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match (self.judge, self.refused) {
            (_, true) => "Judged(refused)",
            (Judge::Ability(_), false) => "Judged(caller)",
            (Judge::System, false) => "Judged(system)",
            (Judge::Nobody, false) => "Judged(nobody)",
        })
    }
}

/// The verdict a wire row is built from: the columns it may hold, and its proof.
pub struct Judgement {
    fields: FieldSet,
    judged: Judged,
}

impl Judgement {
    /// Whether the row holds `column`, which its grants may withhold.
    pub fn permits<C: IdenStatic>(&self, column: C) -> bool {
        !self.judged.refused && self.fields.permits(column.as_str())
    }

    /// The proof the row carries.
    pub fn proof(&self) -> Judged {
        self.judged
    }
}

/// Judge `model`, a row of `E`, for the caller the running unit answers: by the
/// ability installed there, at `Read`, as a row a read through `Repo` under it
/// admitted — a rule the row cannot decide counts as SQL counted it, unless `Repo`
/// reached the row by another action and SQL then said that the caller may not read
/// it. A job holding no ability is system work and reads every exposed column;
/// anywhere else no ability judges, and the row answers no one.
pub fn judge<E: EntityTrait>(model: &E::Model) -> Judgement {
    let reader = Reader::installed();
    let (allowed, withheld, fields) = match &reader {
        Reader::Caller(ability, provenance) => {
            let verdict =
                ability.evaluate::<E>(Action::Read, model, *provenance, &nothing_invented);
            let withheld = verdict.undecided && is_withheld::<E>(ability, model);
            (verdict.allowed && !withheld, withheld, verdict.fields)
        }
        Reader::System => (true, false, FieldSet::All),
        Reader::Nobody => (false, false, FieldSet::Only(HashSet::new())),
    };
    Judgement {
        fields,
        judged: reader.proof(allowed, withheld),
    }
}

/// Whether the running unit asked the database for `model`, and was told that the caller of
/// `ability` may not read it.
fn is_withheld<E: EntityTrait>(ability: &Ability, model: &E::Model) -> bool {
    readable_rows().is_some_and(|rows| {
        !rows.refused_none() && rows.refuses(&asked_row::<E>(ability, key_of::<E>(model)))
    })
}

/// Which ability `ability` is, as an [`AskedRow`] names it.
pub fn ability_id(ability: &Ability) -> u64 {
    ability.id()
}

/// The row of `E` holding `key`, as the caller of `ability` asks to read it.
pub fn asked_row<E: EntityTrait>(
    ability: &Ability,
    key: impl IntoIterator<Item = Value>,
) -> AskedRow {
    AskedRow {
        ability: ability.id(),
        entity: TypeId::of::<E>(),
        key: format!("{:?}", Vec::from_iter(key)),
    }
}

/// The values of `model`'s primary key: none for an entity without one, on which sea-orm's
/// `get_primary_key_value` panics.
pub fn key_of<E: EntityTrait>(model: &E::Model) -> impl Iterator<Item = Value> {
    E::PrimaryKey::iter().map(|key| model.get(key.into_column()))
}

/// Whether the database alone can say if the caller of `ability` may read `model`: a rule on a
/// relation, or by a comparison only it makes, settles it.
pub fn is_undecided<E: EntityTrait>(ability: &Ability, model: &E::Model) -> bool {
    ability
        .evaluate::<E>(Action::Read, model, Provenance::Held, &nothing_invented)
        .undecided
}

/// Why a wire row refused to answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refused {
    /// The caller's grants do not let it read this row.
    Withheld,
    /// Judged under another ability than the one answering: another caller's row,
    /// a cache, a value carried out of the unit that built it.
    JudgedForAnother,
    /// Judged under a caller's ability, and pushed to other connections.
    PushedToOthers,
    /// Built where no ability judged it.
    JudgedByNothing,
}

impl Refused {
    /// The value an incident query groups on.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Withheld => "row_not_granted",
            Self::JudgedForAnother => "judged_for_another",
            Self::PushedToOthers => "pushed_to_others",
            Self::JudgedByNothing => "judged_by_nothing",
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Withheld => "a row the caller may not read",
            Self::JudgedForAnother => "a row judged for another caller",
            Self::PushedToOthers => "a row judged for its caller, pushed to other connections",
            Self::JudgedByNothing => "a row no ability judged",
        })
    }
}

impl Judged {
    /// Whether this row answers the caller the running unit answers: the ability
    /// that judged it is the one installed, and a push to other connections takes a
    /// system row alone. A system row — a job's — answers inside a job, where no
    /// caller is, and nowhere else: carried out of it, it is another caller's.
    pub(crate) fn answers(self) -> Result<(), Refused> {
        match (self.judge, crate::context::installed_id()) {
            (Judge::Nobody, _) => Err(Refused::JudgedByNothing),
            (Judge::Ability(_), _) if audience() == Audience::Others => {
                Err(Refused::PushedToOthers)
            }
            (Judge::Ability(by), Some(answering)) if by == answering => {
                (!self.refused).ok_or(Refused::Withheld)
            }
            (Judge::System, _) if audience() == Audience::Others => Ok(()),
            (Judge::System, None) if current_executor_scope() == Some(ExecutorScope::Job) => Ok(()),
            _ => Err(Refused::JudgedForAnother),
        }
    }

    /// Whether a row of the table `entity` may be written for the caller it answers, every
    /// column at once, as a serializer writes it; a refusal is handed to the edge answering,
    /// which files it once at the unit it names, since a serializer stops at it.
    pub fn serialize_check(&self, entity: &'static str) -> Result<(), Refused> {
        self.answers()
            .inspect_err(|&refused| refuse_answer(self.refused_answer(entity, refused)))
    }

    /// Why a row of the table `entity` refuses the caller it answers, every column at once,
    /// as a field resolving under it reads them; `None` when it answers.
    pub fn refusal(&self, entity: &'static str) -> Option<RefusedAnswer> {
        let refused = self.answers().err()?;
        Some(self.refused_answer(entity, refused))
    }

    /// `refused`, of a row of the table `entity`, as the edge answering hands it on.
    fn refused_answer(&self, entity: &'static str, refused: Refused) -> RefusedAnswer {
        let refusal = match refused {
            Refused::Withheld => AnswerRefusal::Withheld,
            _ => AnswerRefusal::Unjudged,
        };
        let file = match self.asked {
            true => file::<true>,
            false => file::<false>,
        };
        RefusedAnswer::new(refusal, entity, refused.as_str(), file)
    }

    /// Whether the grants of the caller it was judged for refuse it.
    pub fn withheld(&self) -> bool {
        self.refused && matches!(self.judge, Judge::Ability(_))
    }

    /// Whether it is refused, by those grants or for want of a caller.
    pub fn is_refused(&self) -> bool {
        self.refused
    }
}

/// How a row is shown to a caller whose rules it does not decide alone.
const ASKED: &str = "the caller's rules ask more than the row holds, and the database did not say that \
                     they may read it: read it by `Repo::scoped(Read)` where it is exposed, once what \
                     makes it theirs is written";

/// The line a refused row files, naming the unit as its `mounted` line does: a
/// denial at `warn`, a row that reached a caller it was not judged for, a wiring
/// defect, at `error`.
fn file<const IS_ASKED: bool>(
    refused: &RefusedAnswer,
    handler: Option<&Handler>,
    served: ServedAddress<'_>,
) {
    let hint = match refused.refusal() {
        AnswerRefusal::Withheld => IS_ASKED.then_some(ASKED),
        _ => None,
    };
    let host = handler.map(Handler::host_name);
    let method = handler.map(Handler::method);
    macro_rules! filed {
        ($level:ident, $said:literal) => {
            tracing::$level!(
                target: crate::TARGET,
                entity = refused.entity(),
                reason = refused.reason(),
                host,
                method,
                verb = served.verb,
                path = served.path,
                kind = served.kind,
                field = served.field,
                event = served.event,
                tool = served.tool,
                prompt = served.prompt,
                resource = served.resource,
                hint,
                $said,
            )
        };
    }
    match refused.refusal() {
        AnswerRefusal::Withheld => filed!(warn, "a reply's row is withheld from its caller"),
        _ => filed!(error, "a wire row answered a caller it was not judged for"),
    }
}

/// The guard an exposed row puts on each of its GraphQL columns, as [`judged_at`] says it.
#[cfg(feature = "graphql")]
pub fn judged_field(
    judged: Judged,
    entity: &'static str,
    key: bool,
) -> impl Fn(&nest_rs_graphql::async_graphql::Context<'_>) -> nest_rs_graphql::async_graphql::Result<()>
+ Send
+ Sync
+ 'static {
    move |ctx| judged_at(ctx, judged, entity, key)
}

/// Whether a row of the table `entity`, `judged`, answers `ctx`, one of its columns or the object
/// it is: only for the caller it was judged for. `key` is the primary key's, and the object's
/// own, which a row the caller's grants refuse still answers in a mutation's reply
/// alone — a write names the row it wrote (F6) — and nowhere else, so a query or a
/// push never hands a caller the key of a row it may not read, nor says that there is one. A
/// refusal is filed once per operation and reason, however many rows and columns repeat it.
#[cfg(feature = "graphql")]
pub fn judged_at<T>(
    ctx: &nest_rs_graphql::async_graphql::ContextBase<'_, T>,
    judged: Judged,
    entity: &'static str,
    key: bool,
) -> nest_rs_graphql::async_graphql::Result<()> {
    use nest_rs_graphql::async_graphql::parser::types::OperationType;

    let refused = match judged.answers() {
        Ok(()) => return Ok(()),
        Err(Refused::Withheld)
            if key && ctx.query_env.operation.node.ty == OperationType::Mutation =>
        {
            return Ok(());
        }
        Err(refused) => refused,
    };
    nest_rs_graphql::__private::file_below_root(
        ctx,
        &judged.refused_answer(entity, refused),
        nest_rs_graphql::__private::root_site(ctx),
    );
    Err(match refused {
        Refused::Withheld => crate::graphql::forbidden(),
        _ => nest_rs_graphql::denial_to_graphql_error(nest_rs_guards::Denial::internal(
            "a wire row answered a caller it was not judged for",
        )),
    })
}

/// A wire row a push may carry: implemented by `#[expose]` on its wire type, never
/// by hand; local, so a list of rows is told from a row.
pub trait JudgedRow: WireRow {
    /// What it was judged.
    fn judged(&self) -> Judged;
}

/// What a subscription's item holds that the stream can tell: a wire row, a list
/// of them, or either inside an `Option` or a `Result`, the shapes an item of rows
/// takes. Implemented here alone: a downstream crate can name none of them.
pub trait PushedRows: Sized {
    /// The item, where it answers the subscriber; `None` takes it off the stream.
    fn answering(self, site: &'static Site) -> Option<Self>;
}

impl<T: JudgedRow> PushedRows for T {
    fn answering(self, site: &'static Site) -> Option<Self> {
        answers_subscriber(&self, site).then_some(self)
    }
}

/// A list keeps the rows that answer.
impl<T: JudgedRow> PushedRows for Vec<T> {
    fn answering(mut self, site: &'static Site) -> Option<Self> {
        self.retain(|row| answers_subscriber(row, site));
        Some(self)
    }
}

/// `None` passes; a row inside that does not answer takes the item off.
impl<T: PushedRows> PushedRows for Option<T> {
    fn answering(self, site: &'static Site) -> Option<Self> {
        match self {
            Some(held) => held.answering(site).map(Some),
            None => Some(None),
        }
    }
}

/// An error passes; a row inside an `Ok` that does not answer takes the item off.
impl<T: PushedRows, E> PushedRows for Result<T, E> {
    fn answering(self, site: &'static Site) -> Option<Self> {
        match self {
            Ok(held) => held.answering(site).map(Ok),
            Err(failed) => Some(Err(failed)),
        }
    }
}

/// One item a subscription's stream yields, kept only where it answers the
/// subscriber: a wire row its judgement refuses, or one judged for another
/// caller, leaves the stream wherever [`PushedRows`] finds it, and a list keeps
/// the rows that answer. Any other item passes, and its rows refuse every column
/// where they resolve, the key included.
pub struct PushedItem<T>(pub T);

impl<T: PushedRows> PushedItem<T> {
    /// The item, where it answers the subscriber; `site` is the subscription's.
    pub fn kept(self, site: &'static Site) -> Option<T> {
        self.0.answering(site)
    }
}

/// What [`PushedItem::kept`] answers for an item whose rows [`PushedRows`] cannot
/// tell.
pub trait PushedItemFallback<T> {
    /// The item, whole.
    fn kept(self, site: &'static Site) -> Option<T>;
}

impl<T> PushedItemFallback<T> for PushedItem<T> {
    fn kept(self, _site: &'static Site) -> Option<T> {
        Some(self.0)
    }
}

/// Whether a pushed row answers the subscriber polling it: a refusal its grants
/// make is said at `debug`, every subscriber reading its own; a row judged for
/// another caller, a defect of the push, at `error`. Each names the subscription
/// as its `mounted` line does.
fn answers_subscriber<T: JudgedRow>(row: &T, site: &'static Site) -> bool {
    let Some(refused) = row.refusal() else {
        return true;
    };
    let handler = site.handler();
    let (host, method, field) = (handler.host_name(), handler.method(), handler.address());
    if refused.refusal() == AnswerRefusal::Withheld {
        tracing::debug!(
            target: crate::TARGET,
            host,
            method,
            kind = "subscription",
            field,
            reason = refused.reason(),
            hint = row.judged().asked.then_some(ASKED),
            "subscription item withheld",
        );
    } else {
        tracing::error!(
            target: crate::TARGET,
            host,
            method,
            kind = "subscription",
            field,
            reason = refused.reason(),
            "a wire row answered a caller it was not judged for",
        );
    }
    false
}

/// The columns of an `#[expose]`d entity a reply's grant must not withhold: those
/// its wire type cannot answer null, each as `Column::as_str()` names it beside the
/// field declaring it. Submitted by `#[expose]`, never by hand.
pub struct WireColumns {
    /// The entity's `TypeId`.
    pub entity: fn() -> TypeId,
    /// Each column no grant may withhold, and its field's name.
    pub answered: fn() -> Vec<(&'static str, &'static str)>,
}

inventory::collect!(WireColumns);

/// Each `#[expose]`d entity's columns no grant may withhold, beside their fields.
type Answered = HashMap<TypeId, Vec<(&'static str, &'static str)>>;

/// Every `#[expose]`d entity's columns no grant may withhold, read once.
static ANSWERED: LazyLock<Answered> = LazyLock::new(|| {
    inventory::iter::<WireColumns>
        .into_iter()
        .map(|columns| ((columns.entity)(), (columns.answered)()))
        .collect()
});

/// The first column of `entity` a reply's grant permitting `fields` withholds and
/// its wire type cannot answer null, beside the field declaring it.
pub(crate) fn unanswerable(
    entity: TypeId,
    fields: &FieldSet,
) -> Option<(&'static str, &'static str)> {
    ANSWERED
        .get(&entity)?
        .iter()
        .copied()
        .find(|(column, _)| !fields.permits(column))
}

/// The columns of an entity of the framework's own ORM no reply answers null, its key's left
/// out: what `#[entity]` exposes and nothing says may be withheld, submitted by it alone.
#[cfg(feature = "orm")]
pub struct ExposedColumns {
    /// The entity.
    pub entity: TypeId,
    /// The column of each one's field, a group's opening the name of each of its members'.
    pub answered: &'static [&'static str],
}

#[cfg(feature = "orm")]
inventory::collect!(ExposedColumns);

#[cfg(feature = "orm")]
static EXPOSED: LazyLock<HashMap<TypeId, &'static [&'static str]>> = LazyLock::new(|| {
    let exposed = inventory::iter::<ExposedColumns>.into_iter();
    exposed.map(|it| (it.entity, it.answered)).collect()
});

/// [`unanswerable`] of a row of the framework's own ORM, `permitted` being the columns its
/// grant names.
#[cfg(feature = "orm")]
pub(crate) fn unanswerable_in(
    entity: &'static EntityInfo,
    permitted: &[ColumnName],
) -> Option<(&'static str, &'static str)> {
    let answered = EXPOSED.get(&entity.id)?;
    let withheld = entity.columns.iter().find(|column| {
        answered.contains(&column.name.field()) && !permitted.contains(&column.name)
    });
    withheld.map(|column| (column.name.field(), column.field))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nest_rs_database::__private::{with_job_executor, with_request_executor};

    use super::*;
    use crate::AbilityBuilder;
    use crate::context::install_ability;
    use crate::testing::Handle;

    mod org {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "orgs")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub open: bool,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod widget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "widgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub org_id: i32,
            pub note: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {
            #[sea_orm(
                belongs_to = "super::org::Entity",
                from = "Column::OrgId",
                to = "super::org::Column::Id"
            )]
            Org,
        }

        impl ActiveModelBehavior for ActiveModel {}
    }

    fn row(org_id: i32) -> widget::Model {
        widget::Model {
            id: 1,
            org_id,
            note: "kept".into(),
        }
    }

    fn reading(build: impl FnOnce(&mut AbilityBuilder)) -> Arc<Ability> {
        let mut ab = AbilityBuilder::new();
        build(&mut ab);
        Arc::new(ab.build().expect("a valid rule set"))
    }

    /// What the database said of a row counts where the row does not say it, of that row and for
    /// that caller alone.
    #[tokio::test]
    async fn a_row_the_database_said_its_caller_may_not_read_is_withheld() {
        let open = |ab: &mut AbilityBuilder| {
            ab.can(Action::Read, widget::Entity).when(|p| {
                p.related::<org::Entity, _>(widget::Relation::Org, |o| {
                    o.eq(org::Column::Open, true)
                })
            });
        };
        let own = |ab: &mut AbilityBuilder| {
            ab.can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::OrgId, 7));
        };
        for (ability, asked) in [(reading(open), true), (reading(own), false)] {
            let another = reading(open);
            let judged = install_ability(ability.clone(), async {
                assert_eq!(is_undecided::<widget::Entity>(&ability, &row(7)), asked);
                let rows = readable_rows().expect("a unit runs here");
                let said = |ability: &Ability, id: i32, readable| {
                    rows.keep_asked(asked_row::<widget::Entity>(ability, [id.into()]), readable);
                    judge::<widget::Entity>(&row(7)).proof().refused
                };
                [
                    said(&ability, 2, false),
                    said(&another, 1, false),
                    said(&ability, 1, false),
                    said(&ability, 1, true),
                ]
            });
            let judged = with_request_executor(Arc::new(Handle), judged).await;
            assert_eq!(judged, [false, false, asked, false]);
        }
    }

    #[tokio::test]
    async fn a_row_is_judged_by_the_ability_installed_where_it_is_built() {
        let ability = reading(|ab| {
            ab.can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::OrgId, 7))
                .fields([widget::Column::Id, widget::Column::OrgId]);
        });
        let judged = install_ability(ability, async {
            let judgement = judge::<widget::Entity>(&row(7));
            assert!(judgement.permits(widget::Column::OrgId));
            assert!(!judgement.permits(widget::Column::Note));
            assert_eq!(judgement.proof().answers(), Ok(()));
            judgement.proof()
        })
        .await;
        assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
    }

    #[tokio::test]
    async fn a_row_no_grant_admits_is_withheld_whole() {
        let ability = reading(|ab| {
            ab.can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::OrgId, 7));
        });
        install_ability(ability, async {
            let judgement = judge::<widget::Entity>(&row(8));
            assert!(!judgement.permits(widget::Column::Id));
            assert!(!judgement.permits(widget::Column::Note));
            assert_eq!(judgement.proof().answers(), Err(Refused::Withheld));
        })
        .await;
    }

    #[tokio::test]
    async fn another_ability_of_the_same_rules_is_another_caller() {
        let rules = |ab: &mut AbilityBuilder| {
            ab.can(Action::Read, widget::Entity);
        };
        let judged = install_ability(reading(rules), async {
            judge::<widget::Entity>(&row(7)).proof()
        })
        .await;
        install_ability(reading(rules), async move {
            assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
        })
        .await;
    }

    #[tokio::test]
    async fn a_job_reads_every_column_and_answers_inside_a_job_and_on_a_push_alone() {
        let judged = with_job_executor(Arc::new(Handle), async {
            let judgement = judge::<widget::Entity>(&row(7));
            assert!(judgement.permits(widget::Column::Note));
            judgement.proof()
        })
        .await;
        let in_a_job = with_job_executor(Arc::new(Handle), async { judged.answers() }).await;
        assert_eq!(in_a_job, Ok(()));
        assert_eq!(
            judged.answers(),
            Err(Refused::JudgedForAnother),
            "carried out of every unit"
        );
        let in_a_request =
            with_request_executor(Arc::new(Handle), async { judged.answers() }).await;
        assert_eq!(
            in_a_request,
            Err(Refused::JudgedForAnother),
            "a request holding no ability is a caller all the same"
        );
        assert_eq!(
            nest_rs_core::__private::for_others(|| judged.answers()),
            Ok(())
        );
        let caller = reading(|ab| {
            ab.can(Action::Read, widget::Entity);
        });
        install_ability(caller, async move {
            assert_eq!(judged.answers(), Err(Refused::JudgedForAnother));
            assert_eq!(
                nest_rs_core::__private::for_others(|| judged.answers()),
                Ok(())
            );
        })
        .await;
    }

    #[tokio::test]
    async fn a_request_holding_no_ability_judges_nothing() {
        let judged = with_request_executor(Arc::new(Handle), async {
            judge::<widget::Entity>(&row(7)).proof()
        })
        .await;
        assert_eq!(judged.answers(), Err(Refused::JudgedByNothing));
        assert_eq!(
            judge::<widget::Entity>(&row(7)).proof().answers(),
            Err(Refused::JudgedByNothing)
        );
    }

    #[tokio::test]
    async fn a_callers_row_pushed_to_other_connections_refuses() {
        let ability = reading(|ab| {
            ab.can(Action::Read, widget::Entity);
        });
        install_ability(ability, async {
            let judged = judge::<widget::Entity>(&row(7)).proof();
            assert_eq!(judged.answers(), Ok(()));
            assert_eq!(
                nest_rs_core::__private::for_others(|| judged.answers()),
                Err(Refused::PushedToOthers)
            );
        })
        .await;
    }

    /// A grant comparing two value types only the database compares: a read under it
    /// was filtered by SQL, a push was not.
    #[tokio::test]
    async fn a_rule_no_push_can_decide_grants_it_nothing() {
        let ability = reading(|ab| {
            ab.can(Action::Read, widget::Entity)
                .when(|p| p.eq(widget::Column::Note, 7));
        });
        install_ability(ability, async {
            assert_eq!(judge::<widget::Entity>(&row(7)).proof().answers(), Ok(()));
            let pushed =
                nest_rs_core::__private::as_pushed(|| judge::<widget::Entity>(&row(7)).proof());
            assert_eq!(pushed.answers(), Err(Refused::Withheld));
            assert_eq!(judge::<widget::Entity>(&row(7)).proof().answers(), Ok(()));
        })
        .await;
    }

    #[test]
    fn a_refusal_names_no_value() {
        let printed = format!(
            "{:?}",
            Judged {
                judge: Judge::Ability(3),
                refused: false,
                asked: false,
            }
        );
        assert_eq!(printed, "Judged(caller)");
    }
}
