//! The compiled rule set for one actor, and the four reads the three
//! authorization layers (gate, query filter, the judged wire row) perform against
//! it.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use nest_rs_database::__private::Truth;
use nest_rs_guards::Scope;
use sea_orm::sea_query::Condition;
use sea_orm::{EntityTrait, IdenStatic, Iterable, Value};

use crate::action::Action;
use crate::error::ColumnsRefusedError;
use crate::predicate::{Predicate, no_row, nothing_invented};
#[cfg(feature = "orm")]
use crate::row_rule::RowRuleSet;

/// The `(entity, action)` pairs whose pushed rows an undecidable rule already
/// refused, so a stream refusing every item files one line, not one per item.
static UNDECIDED_ON_PUSH: LazyLock<Mutex<HashSet<(TypeId, Action)>>> =
    LazyLock::new(Mutex::default);

/// The first time an undecidable rule refuses a pushed row of `entity` for `action`
/// in this process, say so: the subscriber sees nothing, and nothing else would.
fn warn_undecidable_on_push(class: TypeId, entity: &'static str, action: Action) {
    let first = UNDECIDED_ON_PUSH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((class, action));
    if first {
        tracing::warn!(
            target: crate::TARGET,
            entity,
            action = action.as_str(),
            reason = "undecidable_on_push",
            "an ability rule cannot be decided on a pushed value",
        );
    }
}

/// Where the rows under a check came from, which decides what a rule the
/// in-memory check cannot decide means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Provenance {
    /// A decorated reply: the unit read these rows through `Repo` under this
    /// ability, for this action, whose SQL applied every rule. Visibility
    /// trusts SQL; fields come from decided grants only.
    Loaded,
    /// A model the caller holds and checks itself ([`Ability::can`]), read for
    /// this action or another, so no read is known to have applied this
    /// action's rules: an undecidable grant grants nothing, an undecidable
    /// denial denies, and no warn is filed — the caller hears `false`.
    Held,
    /// A subscription's item, built as its stream is polled, which no read under
    /// the subscriber's ability filtered: an undecidable grant grants nothing, an
    /// undecidable denial denies.
    Pushed,
}

/// Which columns of an entity a grant permits.
#[derive(Default)]
#[non_exhaustive]
pub enum FieldSet {
    /// No restriction — every column is permitted.
    #[default]
    All,
    /// Only these columns, each as its `Column::as_str()` names it: the
    /// database's name, which a wire row's judgement asks of each column it holds.
    Only(HashSet<&'static str>),
}

impl FieldSet {
    /// Whether the set permits the column `Column::as_str()` names so.
    pub fn permits(&self, column: &str) -> bool {
        match self {
            FieldSet::All => true,
            FieldSet::Only(columns) => columns.contains(column),
        }
    }

    /// Keep every field either set permits.
    fn widen(&mut self, other: &FieldSet) {
        match (&mut *self, other) {
            (FieldSet::All, _) => {}
            (_, FieldSet::All) => *self = FieldSet::All,
            (FieldSet::Only(mine), FieldSet::Only(theirs)) => mine.extend(theirs.iter().copied()),
        }
    }

    /// Keep only the fields both sets permit.
    fn narrow(&mut self, other: &FieldSet) {
        match (&mut *self, other) {
            (_, FieldSet::All) => {}
            (FieldSet::All, FieldSet::Only(theirs)) => *self = FieldSet::Only(theirs.clone()),
            (FieldSet::Only(mine), FieldSet::Only(theirs)) => mine.retain(|f| theirs.contains(f)),
        }
    }

    /// The fields both sets permit.
    pub(crate) fn narrowed(mut self, other: &FieldSet) -> FieldSet {
        self.narrow(other);
        self
    }
}

/// One grant or denial. The condition is precomputed at build time (the actor's
/// values are known then); the typed [`Predicate`] is kept type-erased for the
/// in-memory check, downcast at the call site where the entity's type is known,
/// and absent from a rule nothing narrowed, which holds for every row.
pub(crate) struct Rule {
    pub(crate) inverted: bool,
    pub(crate) condition: Condition,
    pub(crate) when: Option<When>,
    pub(crate) fields: FieldSet,
}

impl PartialEq for Rule {
    fn eq(&self, other: &Rule) -> bool {
        let Rule {
            inverted,
            condition,
            when,
            fields,
        } = other;
        self.inverted == *inverted
            && self.condition == *condition
            && self.when == *when
            && match (&self.fields, fields) {
                (FieldSet::All, FieldSet::All) => true,
                (FieldSet::Only(mine), FieldSet::Only(theirs)) => mine == theirs,
                (FieldSet::All, FieldSet::Only(_)) | (FieldSet::Only(_), FieldSet::All) => false,
            }
    }
}

impl Rule {
    /// The condition of the row as it stands.
    fn standing(&self) -> Condition {
        self.condition.clone()
    }

    /// What a write asks of the one row it finds, or created.
    fn found<E: EntityTrait>(&self) -> Condition {
        self.when
            .as_ref()
            .and_then(When::found::<E>)
            .unwrap_or_else(|| self.condition.clone())
    }

    /// What an update's `RETURNING` asks: a grant its `when` of the row written and its `from`
    /// of the one before, and a denial saying `from` nothing, having been decided where the
    /// update started.
    fn written<E: EntityTrait>(&self) -> Condition {
        if self.barred_by_start() {
            return no_row();
        }
        self.when
            .as_ref()
            .and_then(When::written::<E>)
            .unwrap_or_else(|| self.condition.clone())
    }

    /// Whether [`written`](Self::written) reads `column` of the row written.
    fn reads<E: EntityTrait>(&self, column: E::Column) -> bool {
        !self.barred_by_start()
            && self
                .when
                .as_ref()
                .is_some_and(|when| when.reads::<E>(column))
    }

    /// Whether it is a denial saying `from`.
    fn barred_by_start(&self) -> bool {
        self.inverted && self.when.as_ref().is_some_and(When::says_from)
    }
}

/// The rows a rule's `when` and `from` narrow it to, its entity erased: the predicate a
/// factory wrote, or two of its own conjoined.
pub(crate) enum When {
    /// A `Predicate` of the rule's keyed entity.
    Predicate(Arc<dyn Any + Send + Sync>),
    /// A `Predicate` of the row an update starts from, asked of no row it writes.
    From(Arc<dyn Any + Send + Sync>),
    /// Two narrowings a row meets only by meeting both.
    Both(Arc<When>, Arc<When>),
}

/// Read beside the [`Rule`]'s condition alone, which says every column and value: what is left is
/// whose predicate each is, and which row of an update it reads.
impl PartialEq for When {
    fn eq(&self, other: &When) -> bool {
        match (self, other) {
            (When::Predicate(mine), When::Predicate(theirs))
            | (When::From(mine), When::From(theirs)) => (**mine).type_id() == (**theirs).type_id(),
            (When::Both(mine, theirs), When::Both(other_mine, other_theirs)) => {
                mine == other_mine && theirs == other_theirs
            }
            _ => false,
        }
    }
}

impl When {
    /// What it is on `model`, as SQL would compute it, or `None` when a
    /// predicate is not the keyed entity's (see `predicate_of`).
    fn decide<E: EntityTrait>(
        &self,
        model: &E::Model,
        invented: &dyn Fn(E::Column) -> bool,
    ) -> Option<Truth> {
        match self {
            When::Predicate(predicate) | When::From(predicate) => {
                predicate_of::<E>(&**predicate).map(|predicate| predicate.decide(model, invented))
            }
            When::Both(mine, theirs) => Some(Truth::all(
                [
                    mine.decide::<E>(model, invented)?,
                    theirs.decide::<E>(model, invented)?,
                ]
                .into_iter(),
            )),
        }
    }

    /// The columns its conjunction pins by equality, and those it constrains
    /// any other way; `false` when a predicate is not the keyed entity's.
    fn pins<E: EntityTrait>(
        &self,
        pinned: &mut Vec<(E::Column, Value)>,
        other: &mut Vec<E::Column>,
    ) -> bool {
        match self {
            When::Predicate(predicate) | When::From(predicate) => predicate_of::<E>(&**predicate)
                .map(|predicate| predicate.pins(pinned, other))
                .is_some(),
            When::Both(mine, theirs) => {
                mine.pins::<E>(pinned, other) && theirs.pins::<E>(pinned, other)
            }
        }
    }

    /// What a write asks of it for the one row it finds, or `None` when a predicate is not the
    /// keyed entity's.
    fn found<E: EntityTrait>(&self) -> Option<Condition> {
        Some(match self {
            When::Predicate(predicate) | When::From(predicate) => {
                predicate_of::<E>(&**predicate)?.condition_of_one_row()
            }
            When::Both(mine, theirs) => Condition::all()
                .add(mine.found::<E>()?)
                .add(theirs.found::<E>()?),
        })
    }

    /// What an update's `RETURNING` asks of it, or `None` when a predicate is not the keyed
    /// entity's.
    fn written<E: EntityTrait>(&self) -> Option<Condition> {
        Some(match self {
            When::Predicate(predicate) => predicate_of::<E>(&**predicate)?.condition_of_one_row(),
            When::From(predicate) => predicate_of::<E>(&**predicate)?.condition_of_old(),
            When::Both(mine, theirs) => Condition::all()
                .add(mine.written::<E>()?)
                .add(theirs.written::<E>()?),
        })
    }

    fn says_from(&self) -> bool {
        match self {
            When::Predicate(_) => false,
            When::From(_) => true,
            When::Both(mine, theirs) => mine.says_from() || theirs.says_from(),
        }
    }

    /// Whether the values `set` gives say alone that a row holding them does not meet it.
    fn excludes<E: EntityTrait>(&self, set: &dyn Fn(E::Column) -> Option<Value>) -> bool {
        match self {
            When::Predicate(predicate) => {
                predicate_of::<E>(&**predicate).is_some_and(|predicate| predicate.excludes(set))
            }
            // The row an update starts from holds nothing it sets.
            When::From(_) => false,
            When::Both(mine, theirs) => mine.excludes::<E>(set) || theirs.excludes::<E>(set),
        }
    }

    /// Whether it reads `column` of a row an update writes; `true` when a predicate is not the
    /// keyed entity's, so an update it cannot be read for is judged, never let through.
    fn reads<E: EntityTrait>(&self, column: E::Column) -> bool {
        match self {
            When::Predicate(predicate) => {
                predicate_of::<E>(&**predicate).is_none_or(|predicate| predicate.reads(column))
            }
            When::From(_) => false,
            When::Both(mine, theirs) => mine.reads::<E>(column) || theirs.reads::<E>(column),
        }
    }
}

/// The authorization rules compiled for a single actor. Built by an
/// [`AbilityFactory`](crate::AbilityFactory) and consumed by the access guard
/// ([`can_class`](Ability::can_class)), the query pre-filter
/// ([`condition_for`](Ability::condition_for)), and the judgement each wire row
/// passes where it is built ([`can`](Ability::can) /
/// [`permitted_fields`](Ability::permitted_fields)).
///
/// Narrowed by another policy or by [`with_ability`](crate::with_ability), it holds
/// each rule set whole beside the first and allows what every one of them allows: a
/// row meets the condition of each, and shows a column where each, read alone, shows it.
pub struct Ability {
    /// Which ability this is, minted once: a wire row judged under it names it,
    /// and answers only where it is the one installed. A pointer would be reused
    /// once this one is dropped.
    id: u64,
    /// The rules of the first factory asked.
    first: Arc<RuleSet>,
    /// Every other rule set it was narrowed to, each kept whole beside the first: multiplied
    /// out, their rules would grow by a factor at each narrowing, and nested, what reads or
    /// drops them would take a stack frame each.
    further: Vec<Arc<RuleSet>>,
}

/// The rules one factory wrote for one actor.
#[derive(Default, PartialEq)]
pub(crate) struct RuleSet {
    rules: HashMap<(Action, TypeId), Vec<Rule>>,
    /// What each grant this actor's credential could not reach lacks, in
    /// declaration order — recorded when [`RuleSpec::requires_scope`] withholds
    /// one, so a refusal can name what to ask for instead of being an opaque
    /// `403`.
    ///
    /// [`RuleSpec::requires_scope`]: crate::RuleSpec::requires_scope
    withheld: HashMap<(Action, TypeId), Vec<Vec<Scope>>>,
    visitor: bool,
    /// The rules on the entities the framework's own ORM reads.
    #[cfg(feature = "orm")]
    pub(crate) rows: RowRuleSet,
}

/// What a class is asked of a rule on it, whichever ORM reads its rows.
struct RuleShape {
    inverted: bool,
    /// Whether some row does not meet it.
    narrowed: bool,
    /// Whether it names no column.
    whole: bool,
}

/// The next [`Ability::id`]: never `0`, and never one an earlier ability held.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Default for Ability {
    fn default() -> Self {
        Self::of(RuleSet::default())
    }
}

impl Ability {
    /// An ability of its own holding `rules`.
    pub(crate) fn of(rules: RuleSet) -> Self {
        Self::holding(Arc::new(rules), Vec::new())
    }

    fn holding(first: Arc<RuleSet>, further: Vec<Arc<RuleSet>>) -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            first,
            further,
        }
    }

    /// Every rule set it holds, a row and a caller having to pass each.
    pub(crate) fn sets(&self) -> impl Iterator<Item = &Arc<RuleSet>> {
        std::iter::once(&self.first).chain(&self.further)
    }

    /// Whether each rule set has a grant opening the concrete `action`: no row is reached where
    /// one has none.
    pub(crate) fn grants(&self, action: Action, class: TypeId) -> bool {
        self.sets().all(|rules| rules.grants(action, class))
    }

    /// Which ability this is: two hold one id only if they are one.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Whether `other` answers every question as this one does, whichever was built first, but
    /// for one a create's re-check settles: `eq(column, None)` and `is_null(column)` are one
    /// condition, and the first alone [pins](Self::pinned_values) the `NULL` it equates.
    pub(crate) fn rules_as(&self, other: &Ability) -> bool {
        self.keeps_to(other) && other.keeps_to(self)
    }

    /// Whether every rule set of `given` is one of its own, so that narrowing it to `given`
    /// changes nothing.
    pub(crate) fn keeps_to(&self, given: &Ability) -> bool {
        self.id == given.id || given.sets().all(|rules| self.holds(rules))
    }

    fn holds(&self, given: &Arc<RuleSet>) -> bool {
        self.sets()
            .any(|rules| Arc::ptr_eq(rules, given) || rules == given)
    }

    /// What it and `given` both allow: itself where it [keeps to](Self::keeps_to) `given`,
    /// else its rule sets with those of `given` it does not hold.
    pub(crate) fn narrowed_to(self: &Arc<Self>, given: &Arc<Ability>) -> Arc<Ability> {
        let missing: Vec<_> = given.sets().filter(|rules| !self.holds(rules)).collect();
        if missing.is_empty() {
            return Arc::clone(self);
        }
        let further = self.further.iter().chain(missing).cloned().collect();
        Arc::new(Self::holding(Arc::clone(&self.first), further))
    }

    /// Every rule of the concrete `action` on `class`, rule set after rule set.
    fn rules_for(&self, action: Action, class: TypeId) -> impl Iterator<Item = &Rule> {
        self.sets()
            .flat_map(move |rules| rules.rules_for(action, class))
    }

    /// The concrete actions a site gated on `action` holds a caller to, `Read` alone standing
    /// for [`Action::Manage`]'s only where no rule set names one of them.
    fn actions_at_site(&self, action: Action, class: TypeId) -> &'static [Action] {
        self.sets()
            .map(|rules| rules.actions_at_site(action, class))
            .max_by_key(|actions| actions.len())
            .unwrap_or_default()
    }

    /// The scopes one grant of `action` on `class` lacks: every one of them
    /// is needed, and together with what the credential holds they suffice —
    /// RFC 6750 §3's `scope`, what a client asks for next.
    ///
    /// When several grants would have allowed it, the set is the one asking for
    /// fewest, the action's own grant before the [`Action::Manage`] wildcard's and
    /// the first declared among those asking as many. Never a union, which would make
    /// a client ask for more than it needs.
    ///
    /// At a site gated on [`Action::Manage`], which needs every action, the set is
    /// the smallest lifting them all: one grant of each refused action, each scope
    /// once, or a grant of the wildcard, which opens the four, when it asks for
    /// fewer. Ties go to each action's own smallest grant. The search over those
    /// choices is bounded; past its bound it keeps the smallest set it met.
    ///
    /// Under several policies the set opens what each refusing one lacks, so the
    /// next does not refuse the token it asks for.
    ///
    /// Read it only after [`can_class`](Self::can_class) said no: a withheld rule
    /// and a granted one can coexist. Empty means the refusal was not about scope
    /// — a denial nothing narrows among them, which no scope lifts, or an
    /// action no grant would open, under one policy that refuses.
    pub fn missing_scopes(&self, action: Action, class: TypeId) -> Vec<Scope> {
        let mut lacking = Vec::new();
        for rules in self.sets() {
            let Some(withheld) = rules.lacking(action, class) else {
                return Vec::new();
            };
            lacking.extend(withheld);
        }
        let mut covers = vec![
            cover(&lacking, |set| set.own.clone()),
            cover(&lacking, Lacking::by_the_wildcard),
        ];
        // One rule set never asks fewer for mixing them: a grant of the wildcard lifts it whole.
        if lacking.len() > 1 {
            covers.push(cover(&lacking, Lacking::by_either));
        }
        covers.into_iter().min_by_key(Vec::len).unwrap_or_default()
    }

    /// Whether these rules came from
    /// [`AbilityFactory::define_visitor`](crate::AbilityFactory::define_visitor)
    /// — i.e. the caller is **anonymous**.
    ///
    /// The enforcement layers ignore it; a transport admitting anonymous callers
    /// reads it so a `define_visitor` grant cannot satisfy an `#[authorize]`
    /// operation. Read it from a guard, a posture attribute's gate or what opens a
    /// unit's reads to its caller, only.
    pub fn is_visitor(&self) -> bool {
        self.sets().any(|rules| rules.visitor)
    }

    /// Layer ① — the coarse, class-level gate every edge's posture runs: is
    /// there any grant for this action on this class, an entity's or a
    /// capability, and no denial that holds for every row?
    ///
    /// A denial nothing narrows matches every row, so it refuses here, before
    /// anything runs for the caller. What narrows a grant or a denial is left to
    /// the rows: layers ② and ③ enforce it, not this gate.
    ///
    /// [`Action::Manage`] asks it of every concrete action: a denial of one
    /// refuses it, four separate grants pass it.
    pub fn can_class(&self, action: Action, class: TypeId) -> bool {
        self.sets().all(|rules| rules.can_class(action, class))
    }

    /// Whether a denial nothing narrows bars `action` on `class`: it
    /// matches every row, so no grant and no scope lifts it.
    pub(crate) fn denied_outright(&self, action: Action, class: TypeId) -> bool {
        self.sets()
            .any(|rules| rules.denied_outright(action, class))
    }

    /// Whether some grant opens `action` on `class` and none of them narrows its
    /// columns: every row a read admits under this ability ships whole, and a write
    /// it admits sets what it likes.
    ///
    /// [`Action::Manage`] asks it of every concrete action: one narrowed, or one no
    /// grant opens, answers `false`.
    pub fn grants_every_column(&self, action: Action, class: TypeId) -> bool {
        self.sets()
            .all(|rules| rules.grants_every_column(action, class))
    }

    /// Layer ② — the query pre-filter: `(OR of grant conditions) AND NOT (OR of
    /// denial conditions)`. With no grant the result matches nothing (`1 = 0`).
    ///
    /// [`Action::Manage`] conjoins every concrete action's, a row having to pass
    /// each; where only `Manage` rules exist, that is this one condition.
    pub fn condition_for<E: EntityTrait>(&self, action: Action) -> Condition {
        conjoined(self.sets().map(|rules| rules.condition_for::<E>(action)))
    }

    /// Layer ② for a write setting `columns`: the rows on which the grants of
    /// `action` that match the row permit each of them, as a wire row's judgement
    /// reads its columns off the union of the grants it meets. So `(OR of the grants
    /// permitting one column) AND (… for each other) AND NOT (OR of denials)`, which
    /// runs in the write's own statement, a relational rule exact, in no round trip.
    ///
    /// No grant permitting a column, no row could take the write, and
    /// [`ColumnsRefusedError`] names each such column. A grant with no `.fields` permits
    /// every column, so where none narrows this is
    /// [`condition_for`](Self::condition_for), as it is for no column at all.
    /// [`Action::Manage`] conjoins every concrete action's, or names each column one refuses.
    ///
    /// ```
    /// # use nest_rs_authz::{AbilityBuilder, Action};
    /// # mod post {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "posts")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         pub id: i32,
    /// #         pub title: String,
    /// #         pub status: String,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// let mut ab = AbilityBuilder::new();
    /// ab.can(Action::Update, post::Entity).fields([post::Column::Title]);
    /// let ability = ab.build()?;
    ///
    /// let writes = [post::Column::Title];
    /// assert!(ability.condition_for_columns::<post::Entity>(Action::Update, &writes).is_ok());
    ///
    /// let writes = [post::Column::Title, post::Column::Status];
    /// let refused = ability
    ///     .condition_for_columns::<post::Entity>(Action::Update, &writes)
    ///     .unwrap_err();
    /// assert_eq!(refused.columns, ["status"]);
    /// # Ok::<(), nest_rs_authz::MalformedRuleError>(())
    /// ```
    pub fn condition_for_columns<E: EntityTrait>(
        &self,
        action: Action,
        columns: &[E::Column],
    ) -> Result<Condition, ColumnsRefusedError> {
        let columns: Vec<&'static str> = columns.iter().map(IdenStatic::as_str).collect();
        self.condition_setting(&columns, |rules| {
            rules.condition_for_columns::<E>(action, &columns)
        })
    }

    /// The conditions `of` reads for a write setting `columns`, conjoined, or every column a
    /// rule set refuses, in the order asked.
    fn condition_setting(
        &self,
        columns: &[&'static str],
        of: impl Fn(&RuleSet) -> Result<Condition, ColumnsRefusedError>,
    ) -> Result<Condition, ColumnsRefusedError> {
        if self.further.is_empty() {
            return of(&self.first);
        }
        let readings = self
            .sets()
            .map(|rules| of(rules).map_err(|refused| refused.columns));
        let conditions = all_setting(columns, readings);
        let conditions = conditions.map_err(|columns| ColumnsRefusedError { columns });
        conditions.map(conjoined)
    }

    /// The column values the grants of `action` on `E` pin by equality — CASL's
    /// `rulesToFields`: what a fresh row must hold to fall in scope, which
    /// `nest_rs::seaorm::Creatable` fills on a create where the input left a
    /// column unset.
    ///
    /// A column is kept only when every grant constraining it pins it with
    /// `eq` to one value; a grant leaving it free admits any. Two grants
    /// pinning it apart, or one constraining it any other way (`is_in`, a
    /// comparison, a null test, inside `any` or `not`), leave it out, and the
    /// scope check decides. A grant with no `when` and a denial pin nothing.
    /// [`Action::Manage`] reads every concrete action's grants, a row having to
    /// fall in each one's scope. Under several policies, an action one of them
    /// grants nothing of pins nothing.
    pub fn pinned_values<E: EntityTrait>(&self, action: Action) -> Vec<(E::Column, Value)> {
        let mut agreed: Vec<(E::Column, Value)> = Vec::new();
        let mut contested: Vec<E::Column> = Vec::new();
        let mut pinned = Vec::new();
        let class = TypeId::of::<E>();
        // An action one rule set grants nothing of admits no row, so its grants pin none.
        let granted = (self.actions_at_site(action, class).iter())
            .filter(|&&action| self.grants(action, class));
        for rule in granted.flat_map(|&action| self.rules_for(action, class)) {
            let Some(when) = rule.when.as_ref().filter(|_| !rule.inverted) else {
                continue;
            };
            // Unreachable (see `predicate_of`): a rule this read cannot see pins
            // nothing at all.
            if !when.pins::<E>(&mut pinned, &mut contested) {
                return Vec::new();
            }
            for (column, value) in pinned.drain(..) {
                match agreed.iter().find(|(held, _)| same_column(held, &column)) {
                    Some((_, held)) if *held == value => {}
                    Some(_) => contested.push(column),
                    None => agreed.push((column, value)),
                }
            }
        }
        agreed.retain(|(column, _)| !contested.iter().any(|c| same_column(c, column)));
        agreed
    }

    /// Layer ③ — instance check: at least one grant matches this model and no
    /// denial does (a denial overrides), decided on the model alone, with no
    /// query.
    ///
    /// The model cannot show a relation, nor compare two value types only the
    /// database compares: a grant resting on one grants nothing here, and a
    /// denial resting on one denies. Where such a rule decides, ask SQL with
    /// `nest_rs::seaorm::Repo::can`, one indexed query under the action's own
    /// condition.
    ///
    /// [`Action::Manage`] holds the model to every concrete action.
    pub fn can<E: EntityTrait>(&self, action: Action, model: &E::Model) -> bool {
        self.sets().all(|rules| rules.can::<E>(action, model))
    }

    /// The single rule scan behind [`can`](Self::can),
    /// [`permitted_fields`](Self::permitted_fields) and the judgement a wire row
    /// passes where it is built: one pass yields both answers.
    ///
    /// A rule the row decides counts as SQL counts it, `UNKNOWN` included.
    /// `invented` names the columns the row was given rather than read, and
    /// `provenance` says what a rule left undecided means.
    ///
    /// A reply at a site gated on [`Action::Manage`] shows what the caller may
    /// read, so `Manage` reads `Read`'s rules here; [`can`](Self::can) asks each
    /// concrete action itself.
    pub(crate) fn evaluate<E: EntityTrait>(
        &self,
        action: Action,
        model: &E::Model,
        provenance: Provenance,
        invented: &dyn Fn(E::Column) -> bool,
    ) -> Verdict {
        let action = match action {
            Action::Manage => Action::Read,
            concrete => concrete,
        };
        let of = |rules: &RuleSet| rules.evaluate::<E>(action, model, provenance, invented);
        let verdict = self
            .further
            .iter()
            .fold(of(&self.first), |all, rules| all.and(of(rules)));
        if verdict.undecided && provenance == Provenance::Pushed {
            warn_undecidable_on_push(TypeId::of::<E>(), E::default().table_name(), action);
        }
        verdict
    }

    /// Layer ③ — the union of permitted fields across the grants that match this
    /// model. An unrestricted matching grant permits every field.
    ///
    /// A grant the row alone cannot decide widens nothing; when only such grants
    /// admit the row, it keeps the fields every one of them permits.
    /// [`Action::Manage`] reads [`Action::Read`]'s grants.
    pub fn permitted_fields<E: EntityTrait>(&self, action: Action, model: &E::Model) -> FieldSet {
        self.evaluate::<E>(action, model, Provenance::Loaded, &nothing_invented)
            .fields
    }
}

/// The conditions of several rule sets, a row having to meet each: one alone stays as it is.
fn conjoined(conditions: impl IntoIterator<Item = Condition>) -> Condition {
    let mut conditions = conditions.into_iter();
    match (conditions.next(), conditions.next()) {
        (Some(alone), None) => alone,
        (mine, theirs) => (mine.into_iter().chain(theirs).chain(conditions))
            .fold(Condition::all(), Condition::add),
    }
}

/// What a write setting `columns` runs under where every one of `readings` must permit it:
/// each one's condition, or every column any refuses, in the order asked.
pub(crate) fn all_setting<C: Copy + PartialEq, T>(
    columns: &[C],
    readings: impl Iterator<Item = Result<T, Vec<C>>>,
) -> Result<Vec<T>, Vec<C>> {
    let mut conditions = Vec::new();
    let mut refused = Vec::new();
    for reading in readings {
        match reading {
            Ok(condition) => conditions.push(condition),
            Err(columns) => refused.extend(columns),
        }
    }
    if refused.is_empty() {
        return Ok(conditions);
    }
    let asked = columns.iter().copied();
    Err(asked.filter(|column| refused.contains(column)).collect())
}

/// [`Ability`]'s reads, each by the rules one factory wrote.
impl RuleSet {
    pub(crate) fn add_rule(&mut self, action: Action, class: TypeId, rule: Rule) {
        self.rules.entry((action, class)).or_default().push(rule);
    }

    /// Record that a grant was withheld for lack of `scopes`. The grant itself
    /// is never added — a withheld grant must not widen anything.
    pub(crate) fn withhold(&mut self, action: Action, class: TypeId, scopes: Vec<Scope>) {
        self.withheld
            .entry((action, class))
            .or_default()
            .push(scopes);
    }

    pub(crate) fn mark_visitor(&mut self) {
        self.visitor = true;
    }

    /// Rules a concrete `action` reads on `class`: those keyed under the action
    /// itself plus those under [`Action::Manage`] (the action wildcard).
    fn rules_for(&self, action: Action, class: TypeId) -> impl Iterator<Item = &Rule> {
        keys_for(action, class)
            .filter_map(|key| self.rules.get(&key))
            .flatten()
    }

    /// The shape of each rule a concrete `action` reads on `class`.
    fn shapes_for(&self, action: Action, class: TypeId) -> impl Iterator<Item = RuleShape> {
        let rules = self.rules_for(action, class).map(|rule| RuleShape {
            inverted: rule.inverted,
            narrowed: rule.when.is_some(),
            whole: matches!(rule.fields, FieldSet::All),
        });
        #[cfg(feature = "orm")]
        let rules = rules.chain(self.rows.of(action, class).map(|rule| RuleShape {
            inverted: rule.inverted,
            narrowed: rule.narrowed(),
            whole: rule.columns.is_none(),
        }));
        rules
    }

    /// Whether some rule names `action` itself on `class`, and not the wildcard alone.
    fn names(&self, action: Action, class: TypeId) -> bool {
        let named = self.rules.contains_key(&(action, class));
        #[cfg(feature = "orm")]
        let named = named || self.rows.names(action, class);
        named
    }

    /// The concrete actions a site gated on `action` holds a caller to. All four
    /// for [`Action::Manage`], but where no rule names one of them: each then
    /// reads the wildcard's rules alike, and `Read` says it for the others.
    pub(crate) fn actions_at_site(&self, action: Action, class: TypeId) -> &'static [Action] {
        match action {
            Action::Manage
                if !Action::CONCRETE
                    .iter()
                    .any(|&concrete| self.names(concrete, class)) =>
            {
                &[Action::Read]
            }
            _ => action.concrete(),
        }
    }

    /// What these rules withheld that would open a site gated on `action`, nothing where they
    /// open it. `None` where no scope lifts the refusal: a denial bars an action whatever the
    /// row, or nothing withheld opens it.
    fn lacking(&self, action: Action, class: TypeId) -> Option<Vec<Lacking<'_>>> {
        if self.denied_outright(action, class) {
            return None;
        }
        let withheld = |action| -> Vec<&[Scope]> {
            let grants = self.withheld.get(&(action, class));
            grants.into_iter().flatten().map(Vec::as_slice).collect()
        };
        let own: Vec<Vec<&[Scope]>> = action
            .concrete()
            .iter()
            .filter(|&&action| !self.can_class(action, class))
            .map(|&action| withheld(action))
            .collect();
        if own.is_empty() {
            return Some(Vec::new());
        }
        let wildcard = withheld(Action::Manage);
        if !own.iter().any(Vec::is_empty) {
            return Some(vec![Lacking { own, wildcard }]);
        }
        // The wildcard alone opens one of them, and opens the others with it.
        (!wildcard.is_empty()).then(|| {
            vec![Lacking {
                own: vec![wildcard],
                wildcard: Vec::new(),
            }]
        })
    }

    fn can_class(&self, action: Action, class: TypeId) -> bool {
        self.actions_at_site(action, class).iter().all(|&action| {
            let mut granted = false;
            for rule in self.shapes_for(action, class) {
                if rule.inverted && !rule.narrowed {
                    return false;
                }
                granted |= !rule.inverted;
            }
            granted
        })
    }

    /// Whether some grant opens the concrete `action`, a denial or not beside it.
    fn grants(&self, action: Action, class: TypeId) -> bool {
        self.shapes_for(action, class).any(|rule| !rule.inverted)
    }

    fn denied_outright(&self, action: Action, class: TypeId) -> bool {
        self.actions_at_site(action, class).iter().any(|&action| {
            self.shapes_for(action, class)
                .any(|rule| rule.inverted && !rule.narrowed)
        })
    }

    fn grants_every_column(&self, action: Action, class: TypeId) -> bool {
        self.actions_at_site(action, class).iter().all(|&action| {
            let mut grants = self
                .shapes_for(action, class)
                .filter(|rule| !rule.inverted)
                .peekable();
            grants.peek().is_some() && grants.all(|rule| rule.whole)
        })
    }

    fn condition_for<E: EntityTrait>(&self, action: Action) -> Condition {
        let class = TypeId::of::<E>();
        match self.actions_at_site(action, class) {
            [action] => self.condition_of(*action, class, Rule::standing),
            every => every.iter().fold(Condition::all(), |all, &action| {
                all.add(self.condition_of(action, class, Rule::standing))
            }),
        }
    }

    /// [`condition_for`](Self::condition_for) of one concrete action, each rule's
    /// condition read by `of`.
    fn condition_of(
        &self,
        action: Action,
        class: TypeId,
        of: impl Fn(&Rule) -> Condition,
    ) -> Condition {
        let mut grant = Condition::any();
        let mut deny = Condition::any();
        for rule in self.rules_for(action, class) {
            if rule.inverted {
                deny = deny.add(of(rule));
            } else {
                grant = grant.add(of(rule));
            }
        }
        if grant.is_empty() {
            return no_row();
        }
        let mut out = Condition::all().add(grant);
        if !deny.is_empty() {
            out = out.add(deny.not());
        }
        out
    }

    fn condition_for_columns<E: EntityTrait>(
        &self,
        action: Action,
        columns: &[&'static str],
    ) -> Result<Condition, ColumnsRefusedError> {
        let class = TypeId::of::<E>();
        match self.actions_at_site(action, class) {
            [action] => self.condition_of_columns(*action, class, columns, Rule::standing),
            every => {
                let readings = every.iter().map(|&action| {
                    self.condition_of_columns(action, class, columns, Rule::standing)
                        .map_err(|refused| refused.columns)
                });
                let conditions = all_setting(columns, readings)
                    .map_err(|columns| ColumnsRefusedError { columns })?;
                Ok(conditions
                    .into_iter()
                    .fold(Condition::all(), Condition::add))
            }
        }
    }

    /// [`condition_for_columns`](Self::condition_for_columns) of one concrete action, each
    /// rule's condition read by `of`.
    fn condition_of_columns(
        &self,
        action: Action,
        class: TypeId,
        columns: &[&'static str],
        of: impl Fn(&Rule) -> Condition,
    ) -> Result<Condition, ColumnsRefusedError> {
        let grants: Vec<&Rule> = self
            .rules_for(action, class)
            .filter(|rule| !rule.inverted)
            .collect();
        // Each distinct set of grants once: most columns share one.
        let mut permitting: Vec<Vec<usize>> = Vec::new();
        let mut refused = Vec::new();
        for &column in columns {
            let of_column: Vec<usize> = (0..grants.len())
                .filter(|&grant| grants[grant].fields.permits(column))
                .collect();
            if of_column.is_empty() {
                refused.push(column);
            } else if !permitting.contains(&of_column) {
                permitting.push(of_column);
            }
        }
        if !refused.is_empty() {
            return Err(ColumnsRefusedError { columns: refused });
        }
        if permitting.is_empty() {
            return Ok(self.condition_of(action, class, of));
        }
        let mut out = Condition::all();
        for of_column in permitting {
            out = out.add(
                of_column
                    .iter()
                    .fold(Condition::any(), |any, &grant| any.add(of(grants[grant]))),
            );
        }
        let deny = self
            .rules_for(action, class)
            .filter(|rule| rule.inverted)
            .fold(Condition::any(), |any, rule| any.add(of(rule)));
        if !deny.is_empty() {
            out = out.add(deny.not());
        }
        Ok(out)
    }

    fn can<E: EntityTrait>(&self, action: Action, model: &E::Model) -> bool {
        self.actions_at_site(action, TypeId::of::<E>())
            .iter()
            .all(|&action| {
                self.evaluate::<E>(action, model, Provenance::Held, &nothing_invented)
                    .allowed
            })
    }

    /// [`Ability::evaluate`] of one concrete action.
    fn evaluate<E: EntityTrait>(
        &self,
        action: Action,
        model: &E::Model,
        provenance: Provenance,
        invented: &dyn Fn(E::Column) -> bool,
    ) -> Verdict {
        let mut granted = false;
        let mut denied = false;
        // The union of the decided grants' field sets: denials decide
        // visibility, never which columns a visible row exposes.
        let mut fields = FieldSet::Only(HashSet::new());
        // The intersection of the undecided grants' field sets, `None` while
        // there is none.
        let mut undecided_grants: Option<FieldSet> = None;
        let mut undecided_denial = false;
        for rule in self.rules_for(action, TypeId::of::<E>()) {
            let truth = match &rule.when {
                None => Truth::True,
                Some(when) => match when.decide::<E>(model, invented) {
                    Some(truth) => truth,
                    None => {
                        // Unreachable type mismatch (see `predicate_of`) — fail
                        // closed: a broken denial denies, a broken grant never widens.
                        denied |= rule.inverted;
                        continue;
                    }
                },
            };
            match (truth, rule.inverted) {
                // `NOT UNKNOWN` is `UNKNOWN`, so SQL's filter drops a row its
                // denial cannot compare as surely as one it matches.
                (Truth::True | Truth::Unknown, true) => denied = true,
                // Only `Loaded` reads the undecided grants' fields, and `can`
                // (`Held`) reads no field at all: neither builds a set it drops.
                (Truth::True, false) => {
                    granted = true;
                    if provenance != Provenance::Held {
                        fields.widen(&rule.fields);
                    }
                }
                (Truth::Undecidable, true) => undecided_denial = true,
                (Truth::Undecidable, false) => {
                    let shared = undecided_grants.get_or_insert(FieldSet::All);
                    if provenance == Provenance::Loaded {
                        shared.narrow(&rule.fields);
                    }
                }
                (Truth::False, _) | (Truth::Unknown, false) => {}
            }
        }
        // A decided grant met an undecided denial, or no grant was decided and an
        // undecided one would have matched.
        let undecided =
            !denied && ((granted && undecided_denial) || (!granted && undecided_grants.is_some()));
        match provenance {
            // The row passed `(OR grants) AND NOT (OR denials)` in SQL, so when
            // no decided grant matched, an undecided one did, and no denial did.
            // Its fields are the narrowest set every undecided grant permits.
            Provenance::Loaded => {
                let (allowed, fields) = match undecided_grants {
                    Some(shared) if !granted => (!denied, shared),
                    _ => (granted && !denied, fields),
                };
                Verdict {
                    allowed,
                    fields,
                    undecided,
                }
            }
            Provenance::Held | Provenance::Pushed => Verdict {
                allowed: granted && !denied && !undecided_denial,
                fields,
                undecided,
            },
        }
    }
}

/// What one rule set withheld at a site it refuses: a grant of each action refused lifts it,
/// or one of the wildcard, which opens them all.
struct Lacking<'a> {
    own: Vec<Vec<&'a [Scope]>>,
    wildcard: Vec<&'a [Scope]>,
}

impl<'a> Lacking<'a> {
    /// One choice, a grant of the wildcard, where it withheld one.
    fn by_the_wildcard(&self) -> Vec<Vec<&'a [Scope]>> {
        match self.wildcard.is_empty() {
            true => self.own.clone(),
            false => vec![self.wildcard.clone()],
        }
    }

    /// Each action's own grants, then the wildcard's.
    fn by_either(&self) -> Vec<Vec<&'a [Scope]>> {
        let either = |own: &Vec<&'a [Scope]>| [own.as_slice(), self.wildcard.as_slice()].concat();
        self.own.iter().map(either).collect()
    }
}

/// The [`smallest_cover`] of the choices `of` reads off each rule set.
fn cover<'a>(
    lacking: &[Lacking<'a>],
    of: impl Fn(&Lacking<'a>) -> Vec<Vec<&'a [Scope]>>,
) -> Vec<Scope> {
    smallest_cover(&lacking.iter().flat_map(of).collect::<Vec<_>>())
}

/// How many partial unions [`smallest_cover`] extends before it keeps what it has: the
/// refusal path pays a bounded search however many grants a factory declares.
const COVER_STEPS: usize = 1024;

/// The smallest union of one set from each of `choices`, each scope once, in the
/// order the choices and their scopes come: each choice's fewest first, replaced only
/// by a union asking for strictly fewer.
fn smallest_cover(choices: &[Vec<&[Scope]>]) -> Vec<Scope> {
    fn extend(
        choices: &[Vec<&[Scope]>],
        held: &mut Vec<Scope>,
        best: &mut Vec<Scope>,
        steps: &mut usize,
    ) {
        let Some((first, rest)) = choices.split_first() else {
            if held.len() < best.len() {
                best.clone_from(held);
            }
            return;
        };
        for grant in first {
            if *steps >= COVER_STEPS {
                return;
            }
            *steps += 1;
            let before = held.len();
            for &scope in *grant {
                if !held.contains(&scope) {
                    held.push(scope);
                }
            }
            if held.len() < best.len() {
                extend(rest, held, best, steps);
            }
            held.truncate(before);
        }
    }

    let mut best = Vec::new();
    let fewest = choices
        .iter()
        .filter_map(|grants| grants.iter().min_by_key(|grant| grant.len()));
    for &scope in fewest.flat_map(|grant| grant.iter()) {
        if !best.contains(&scope) {
            best.push(scope);
        }
    }
    extend(choices, &mut Vec::new(), &mut best, &mut 0);
    best
}

/// The rule-map keys a concrete `action` reads: its own, then the wildcard's. A
/// site gated on [`Action::Manage`] reads each concrete action, never this with
/// `Manage` itself.
fn keys_for(action: Action, class: TypeId) -> impl Iterator<Item = (Action, TypeId)> {
    [(action, class), (Action::Manage, class)].into_iter()
}

/// Whether two columns are one: sea-orm's `Column` enums derive no `PartialEq`.
fn same_column<C: IdenStatic>(a: &C, b: &C) -> bool {
    a.as_str() == b.as_str()
}

/// What one rule scan concluded about a model: whether it is visible, and which
/// of its columns the matching grants expose.
pub(crate) struct Verdict {
    pub(crate) allowed: bool,
    pub(crate) fields: FieldSet,
    /// Whether a rule the row cannot decide settles it, and nothing else does: refused by it,
    /// but where a read is taken to have applied it.
    pub(crate) undecided: bool,
}

impl Verdict {
    /// What two rule sets conclude together.
    fn and(self, other: Self) -> Self {
        Self {
            allowed: self.allowed && other.allowed,
            undecided: (self.undecided || other.undecided)
                && (self.allowed || self.undecided)
                && (other.allowed || other.undecided),
            fields: self.fields.narrowed(&other.fields),
        }
    }
}

/// Recover a rule's typed predicate. A mismatch cannot happen (rules are keyed
/// by `TypeId::of::<E>()`), and fails closed at the call sites, never panics.
fn predicate_of<E: EntityTrait>(predicate: &(dyn Any + Send + Sync)) -> Option<&Predicate<E>> {
    let predicate = predicate.downcast_ref::<Predicate<E>>();
    if predicate.is_none() {
        tracing::error!(
            target: crate::TARGET,
            reason = "predicate_type_mismatch",
            "ability rule predicate does not match its keyed entity — failing closed",
        );
    }
    predicate
}

/// Whether the values `set` gives say alone that the row a write of `action`, a concrete one,
/// leaves is outside its caller's grants: under one rule set at least, no grant permitting some
/// column of `chosen`, its caller's, admits them. It reads no row.
pub fn is_outside<E: EntityTrait>(
    ability: &Ability,
    action: Action,
    chosen: &[E::Column],
    set: &dyn Fn(E::Column) -> Option<Value>,
) -> bool {
    ability.sets().any(|rules| {
        let grants = rules.rules_for(action, TypeId::of::<E>());
        let admitting: Vec<&FieldSet> = grants
            .filter(|rule| !rule.inverted)
            .filter(|rule| !(rule.when.as_ref()).is_some_and(|when| when.excludes::<E>(set)))
            .map(|rule| &rule.fields)
            .collect();
        let permitted = |column: &E::Column| {
            let column = column.as_str();
            admitting.iter().any(|fields| fields.permits(column))
        };
        admitting.is_empty() || !chosen.iter().all(permitted)
    })
}

/// The condition the one row of `E` a write finds, or created, must meet: the rules of `action`,
/// a concrete one, permitting each column of `chosen`, its caller's
/// ([`Ability::condition_for_columns`]), asked of the row by its own keys.
pub fn found_row<E: EntityTrait>(
    ability: &Ability,
    action: Action,
    chosen: &[E::Column],
) -> Result<Condition, ColumnsRefusedError> {
    let chosen: Vec<&'static str> = chosen.iter().map(IdenStatic::as_str).collect();
    ability.condition_setting(&chosen, |rules| {
        rules.condition_of_columns(action, TypeId::of::<E>(), &chosen, Rule::found::<E>)
    })
}

/// What the row an update writes is held to ([`written_row`]).
#[non_exhaustive]
pub struct WrittenRow {
    /// The condition the row must meet as its statement stored it, for that statement's
    /// `RETURNING` alone: a `from` in it reads PostgreSQL's `old`.
    pub condition: Condition,
    /// The columns the rules read of it, as the table names them and in the entity's order.
    pub read: Vec<&'static str>,
    /// Those of [`read`](Self::read) its caller set, the only ones a refusal may tell it.
    pub refused: Vec<&'static str>,
}

/// What an update holds the row it writes to: its grants, each asked of the row as stored, but
/// for what it says in `from`, asked of the one before. A grant's `.fields` must permit each
/// column of `chosen`, its caller's. `None` when no `Update` rule reads a column of the row
/// written.
pub fn written_row<E: EntityTrait>(ability: &Ability, chosen: &[E::Column]) -> Option<WrittenRow> {
    let class = TypeId::of::<E>();
    let is_read = |column: &E::Column| {
        let mut rules = ability.rules_for(Action::Update, class);
        rules.any(|rule| rule.reads::<E>(*column))
    };
    let read: Vec<E::Column> = E::Column::iter().filter(is_read).collect();
    if read.is_empty() {
        return None;
    }
    let is_chosen = |column: &E::Column| chosen.iter().any(|set| same_column(set, column));
    let refused: Vec<E::Column> = read.iter().copied().filter(is_chosen).collect();
    let names = |columns: &[E::Column]| -> Vec<&'static str> {
        columns.iter().map(IdenStatic::as_str).collect()
    };
    let chosen = names(chosen);
    let condition = ability
        .condition_setting(&chosen, |rules| {
            rules.condition_of_columns(Action::Update, class, &chosen, Rule::written::<E>)
        })
        // A column no grant permits is refused before the write: closed all the same.
        .unwrap_or_else(|_| no_row());
    Some(WrittenRow {
        condition,
        read: names(&read),
        refused: names(&refused),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predicate::PredicateBuilder;

    mod widget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "widgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod gadget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "gadgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod org {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "orgs")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod post {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "posts")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub org_id: i32,
            pub title: String,
            /// The post this one replies to; `None` for a thread's root.
            pub parent_id: Option<i32>,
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

    fn a_post() -> post::Model {
        post::Model {
            id: 1,
            org_id: 7,
            title: "hello".into(),
            parent_id: None,
        }
    }

    fn in_org(id: i32) -> impl FnOnce(PredicateBuilder<post::Entity>) -> Predicate<post::Entity> {
        move |p| p.related::<org::Entity, _>(post::Relation::Org, |o| o.eq(org::Column::Id, id))
    }

    /// The ability `rules` builds, as a unit holds it.
    fn held(rules: crate::AbilityBuilder) -> Arc<Ability> {
        Arc::new(rules.build().unwrap())
    }

    /// How many of `rows` a reply to a read keeps: the verdict a judged wire row
    /// refuses a row on.
    fn kept(ability: &Ability, rows: &[post::Model]) -> usize {
        rows.iter()
            .filter(|row| {
                ability
                    .evaluate::<post::Entity>(
                        Action::Read,
                        row,
                        Provenance::Loaded,
                        &nothing_invented,
                    )
                    .allowed
            })
            .count()
    }

    /// The columns a narrowed set keeps, sorted; `None` for every column.
    fn only(fields: FieldSet) -> Option<Vec<&'static str>> {
        match fields {
            FieldSet::All => None,
            FieldSet::Only(cols) => {
                let mut cols: Vec<_> = cols.into_iter().collect();
                cols.sort_unstable();
                Some(cols)
            }
        }
    }

    #[test]
    fn two_abilities_are_one_where_every_rule_reads_alike() {
        let variants: [fn(&mut crate::AbilityBuilder); 9] = [
            |_| {},
            |b| drop(b.can(Action::Update, post::Entity)),
            |b| drop(b.cannot(Action::Update, post::Entity)),
            |b| {
                b.can(Action::Update, post::Entity)
                    .when(|p| p.eq(post::Column::Id, 1));
            },
            |b| {
                b.can(Action::Update, post::Entity)
                    .when(|p| p.eq(post::Column::Id, 2));
            },
            |b| {
                b.can(Action::Update, post::Entity)
                    .from(|p| p.eq(post::Column::Id, 1));
            },
            |b| {
                b.can(Action::Update, post::Entity)
                    .fields([post::Column::Id]);
            },
            |b| {
                b.can(Action::Update, post::Entity)
                    .fields([post::Column::Title]);
            },
            |b| {
                b.can(Action::Update, post::Entity)
                    .requires_scope(Scope::new("posts:write"));
            },
        ];
        let builder = |write: fn(&mut crate::AbilityBuilder)| {
            let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(Arc::new([])));
            write(&mut b);
            b
        };
        let abilities = || {
            variants.iter().flat_map(|&write| {
                [
                    builder(write).build().unwrap(),
                    builder(write).build_visitor().unwrap(),
                ]
            })
        };

        for (at, mine) in abilities().enumerate() {
            for (other_at, theirs) in abilities().enumerate() {
                assert_eq!(
                    mine.rules_as(&theirs),
                    at == other_at,
                    "{at} and {other_at}"
                );
            }
        }
    }

    #[test]
    fn two_spellings_of_a_null_read_alike_and_the_equated_one_alone_pins_it() {
        let writing = |rule: fn(&mut crate::AbilityBuilder)| {
            let mut b = crate::AbilityBuilder::new();
            rule(&mut b);
            held(b)
        };
        let equated = writing(|b| {
            b.can(Action::Create, post::Entity)
                .when(|p| p.eq(post::Column::ParentId, None::<i32>));
        });
        let tested = writing(|b| {
            b.can(Action::Create, post::Entity)
                .when(|p| p.is_null(post::Column::ParentId));
        });

        assert!(equated.rules_as(&tested));
        assert_eq!(
            pins(&equated),
            [("parent_id", sea_orm::Value::from(None::<i32>))]
        );
        assert!(pins(&tested).is_empty());
        for ability in [&equated, &tested] {
            assert!(ability.can::<post::Entity>(Action::Create, &a_post()));
        }
    }

    #[test]
    fn a_relational_grant_widens_no_field_set_a_decided_grant_narrows() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity)
            .fields([post::Column::Title]);
        b.can(Action::Read, post::Entity).when(in_org(7));
        let ability = b.build().unwrap();

        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post())),
            Some(vec!["title"]),
        );
    }

    #[test]
    fn undecided_grants_alone_give_the_fields_they_all_share() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity)
            .when(in_org(7))
            .fields([post::Column::Id, post::Column::Title]);
        b.can(Action::Read, post::Entity)
            .when(in_org(8))
            .fields([post::Column::Title, post::Column::OrgId]);
        let ability = b.build().unwrap();

        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post())),
            Some(vec!["title"]),
            "either grant may be the one SQL matched, so only their common field is certain",
        );
    }

    #[test]
    fn a_relational_grant_alone_admits_a_loaded_row_whole() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity).when(in_org(7));
        let ability = b.build().unwrap();

        assert_eq!(kept(&ability, &[a_post()]), 1);
        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post())),
            None,
        );
    }

    #[test]
    fn a_relational_denial_refuses_no_row_its_read_admitted() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity);
        b.cannot(Action::Read, post::Entity).when(in_org(9));
        let ability = b.build().unwrap();

        assert_eq!(kept(&ability, &[a_post(), a_post()]), 2);
    }

    /// The model was read for some action, perhaps not this one, so no read is
    /// known to have applied this action's denial: one the row cannot decide
    /// denies.
    #[test]
    fn the_instance_check_counts_a_relational_denial_as_denying() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity);
        b.cannot(Action::Update, post::Entity).when(in_org(9));
        let ability = b.build().unwrap();

        assert!(
            !ability.can::<post::Entity>(Action::Update, &a_post()),
            "the post may belong to org 9 for all the row shows",
        );
        assert!(ability.can::<post::Entity>(Action::Read, &a_post()));
    }

    /// A row read for `Read` says nothing of `Update`'s relation, so the instance
    /// check grants nothing on it, nor on its negation.
    #[test]
    fn the_instance_check_grants_nothing_on_a_relation_it_cannot_see() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity);
        b.can(Action::Update, post::Entity).when(in_org(7));
        b.can(Action::Delete, post::Entity).when(|p| {
            p.not(p.related::<org::Entity, _>(post::Relation::Org, |o| o.eq(org::Column::Id, 9)))
        });
        let ability = b.build().unwrap();
        let read_for_read = a_post();

        assert!(ability.can::<post::Entity>(Action::Read, &read_for_read));
        assert!(
            !ability.can::<post::Entity>(Action::Update, &read_for_read),
            "the post may belong to any org for all the row shows",
        );
        assert!(!ability.can::<post::Entity>(Action::Delete, &read_for_read));
    }

    /// A relation beside a column the row shows settles nothing that column
    /// decides.
    #[test]
    fn the_instance_check_decides_what_the_row_shows_around_a_relation() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity).when(|p| {
            p.any([
                p.eq(post::Column::OrgId, 7),
                p.related::<org::Entity, _>(post::Relation::Org, |o| o.eq(org::Column::Id, 8)),
            ])
        });
        let ability = b.build().unwrap();

        assert!(ability.can::<post::Entity>(Action::Update, &a_post()));
        assert!(!ability.can::<post::Entity>(
            Action::Update,
            &post::Model {
                org_id: 9,
                ..a_post()
            },
        ));
    }

    /// An `i32` column against an `i64` bound is the database's to compare: a
    /// reply trusts the read that compared it, the instance check grants
    /// nothing on it.
    #[test]
    fn a_grant_across_two_value_types_is_trusted_only_to_a_read() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7_i64));
        let ability = b.build().unwrap();

        assert!(!ability.can::<post::Entity>(Action::Read, &a_post()));
        assert_eq!(kept(&ability, &[a_post()]), 1);
    }

    /// SQL renders `eq(parent_id, None)` as `IS NULL`, so it admitted a root
    /// post through the narrow grant; deciding it `UNKNOWN` would leave the
    /// relational grant's wider field set as the only one in sight.
    #[test]
    fn a_null_bound_grant_keeps_its_field_set_against_a_relational_one() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::ParentId, None::<i32>))
            .fields([post::Column::Id, post::Column::Title]);
        b.can(Action::Read, post::Entity).when(in_org(8));
        let ability = b.build().unwrap();

        assert!(ability.can::<post::Entity>(Action::Read, &a_post()));
        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post())),
            Some(vec!["id", "title"]),
        );
    }

    /// A push refused because no grant matched it says nothing about a rule
    /// the row could not decide, and spends no warn.
    #[test]
    fn a_push_no_grant_admits_files_no_undecidable_warn() {
        const UNDECIDABLE: &str = "an ability rule cannot be decided on a pushed value";
        let logs = nest_rs_testing::LogCapture::install();
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.cannot(Action::Read, post::Entity).when(in_org(9));
        let ability = b.build().unwrap();
        let push = |org_id| {
            let row = post::Model { org_id, ..a_post() };
            ability
                .evaluate::<post::Entity>(Action::Read, &row, Provenance::Pushed, &nothing_invented)
                .allowed
        };

        assert!(!push(8));
        logs.expect_none(crate::TARGET, UNDECIDABLE);

        assert!(
            !push(7),
            "org 7's grant meets a denial the row cannot decide"
        );
        let event = logs.expect_one(crate::TARGET, UNDECIDABLE);
        assert_eq!(
            event.field("reason").as_deref(),
            Some("undecidable_on_push")
        );
    }

    /// A rule keyed under one entity carrying another's — `AbilityBuilder` cannot build it.
    fn mismatched_rule() -> Rule {
        Rule {
            inverted: false,
            condition: Condition::all(),
            when: Some(When::Predicate(Arc::new(
                Predicate::<gadget::Entity>::Always,
            ))),
            fields: FieldSet::All,
        }
    }

    /// The one predicate a factory's rule narrows its rows by.
    fn narrowing(rule: &Rule) -> &(dyn Any + Send + Sync) {
        match &rule.when {
            Some(When::Predicate(predicate)) => &**predicate,
            _ => panic!("a rule narrowed by one predicate"),
        }
    }

    #[test]
    fn a_predicate_of_another_entity_yields_no_grant_and_is_reported() {
        let logs = nest_rs_testing::LogCapture::install();
        let rule = mismatched_rule();

        assert!(
            predicate_of::<widget::Entity>(narrowing(&rule)).is_none(),
            "a predicate that is not this entity's grants nothing — reading it \
             as unrestricted is the one answer that opens rows",
        );

        let event = logs.expect_one(
            "nest_rs::authz",
            "ability rule predicate does not match its keyed entity — failing closed",
        );
        assert_eq!(event.level, "error");
        assert_eq!(
            event.field("reason").as_deref(),
            Some("predicate_type_mismatch"),
            "{:?}",
            event.fields,
        );
    }

    #[test]
    fn a_grant_no_create_can_read_pins_nothing_at_all() {
        let _logs = nest_rs_testing::LogCapture::install();
        let mut rules = RuleSet::default();
        let class = TypeId::of::<gadget::Entity>();
        rules.add_rule(
            Action::Create,
            class,
            Rule {
                when: Some(When::Predicate(Arc::new(Predicate::<gadget::Entity>::Eq(
                    gadget::Column::Id,
                    1.into(),
                )))),
                ..mismatched_rule()
            },
        );
        rules.add_rule(
            Action::Create,
            class,
            Rule {
                when: Some(When::Predicate(Arc::new(Predicate::<widget::Entity>::Eq(
                    widget::Column::Id,
                    2.into(),
                )))),
                ..mismatched_rule()
            },
        );
        let ability = Ability::of(rules);

        assert!(
            ability
                .pinned_values::<gadget::Entity>(Action::Create)
                .is_empty()
        );
    }

    #[test]
    fn a_predicate_of_the_keyed_entity_is_recovered_in_silence() {
        let logs = nest_rs_testing::LogCapture::install();
        let rule = Rule {
            inverted: false,
            condition: Condition::all(),
            when: Some(When::Predicate(Arc::new(
                Predicate::<widget::Entity>::Always,
            ))),
            fields: FieldSet::All,
        };

        assert!(predicate_of::<widget::Entity>(narrowing(&rule)).is_some());
        logs.expect_none(
            "nest_rs::authz",
            "ability rule predicate does not match its keyed entity — failing closed",
        );
    }

    /// What a create would be filled with, by column name.
    fn pins(ability: &Ability) -> Vec<(&'static str, sea_orm::Value)> {
        pins_for(ability, Action::Create)
    }

    /// What `action`'s grants pin, by column name.
    fn pins_for(ability: &Ability, action: Action) -> Vec<(&'static str, sea_orm::Value)> {
        ability
            .pinned_values::<post::Entity>(action)
            .into_iter()
            .map(|(column, value)| (column.as_str(), value))
            .collect()
    }

    fn org(id: i32) -> (&'static str, sea_orm::Value) {
        ("org_id", id.into())
    }

    #[test]
    fn a_create_grant_pins_every_column_it_equates() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Create, post::Entity).when(|p| {
            p.all([
                p.eq(post::Column::OrgId, 7),
                p.eq(post::Column::Title, "draft"),
            ])
        });
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), [org(7), ("title", "draft".into())]);
    }

    #[test]
    fn the_manage_wildcard_pins_a_create_and_another_action_does_not() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::Title, "read"));
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), [org(7)]);
    }

    #[test]
    fn a_grant_leaving_a_column_free_never_unpins_what_another_pins() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.can(Action::Create, post::Entity).when(|p| {
            p.all([
                p.eq(post::Column::OrgId, 7),
                p.eq(post::Column::Title, "authored"),
            ])
        });
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), [org(7), ("title", "authored".into())]);
    }

    #[test]
    fn grants_pinning_a_column_apart_leave_it_to_the_recheck() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Create, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.can(Action::Create, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 8));
        b.can(Action::Create, post::Entity).when(|p| {
            p.all([
                p.eq(post::Column::Title, "one"),
                p.eq(post::Column::Title, "two"),
            ])
        });
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), []);
    }

    #[test]
    fn a_column_constrained_but_by_equality_is_never_pinned() {
        type Constraint = fn(PredicateBuilder<post::Entity>) -> Predicate<post::Entity>;
        let constraints: [Constraint; 5] = [
            |p| p.is_in(post::Column::OrgId, [7, 8]),
            |p| p.gte(post::Column::OrgId, 7),
            |p| p.is_not_null(post::Column::OrgId),
            |p| p.any([p.eq(post::Column::OrgId, 7)]),
            |p| p.not(p.eq(post::Column::OrgId, 8)),
        ];
        for constraint in constraints {
            let mut b = crate::AbilityBuilder::new();
            b.can(Action::Create, post::Entity)
                .when(|p| p.eq(post::Column::OrgId, 7));
            b.can(Action::Create, post::Entity).when(constraint);
            let ability = b.build().unwrap();

            assert_eq!(pins(&ability), []);
        }
    }

    #[test]
    fn a_denial_and_an_unconditional_grant_pin_nothing() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Create, post::Entity);
        b.cannot(Action::Create, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 9));
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), []);
    }

    #[test]
    fn a_relation_pins_nothing_and_leaves_an_equated_column_pinned() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Create, post::Entity).when(|p| {
            p.all([
                in_org(7)(PredicateBuilder::new()),
                p.eq(post::Column::Title, "related"),
            ])
        });
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), [("title", "related".into())]);
    }

    #[test]
    fn a_grant_withheld_for_its_scope_pins_nothing() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Create, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7))
            .requires_scope(Scope::new("posts:write"));
        let ability = b.build().unwrap();

        assert_eq!(pins(&ability), []);
    }

    /// The query `condition_for` lowers `action` on posts to, as Postgres reads it.
    fn sql(ability: &Ability, action: Action) -> String {
        use sea_orm::{DatabaseBackend, QueryFilter, QueryTrait};
        post::Entity::find()
            .filter(ability.condition_for::<post::Entity>(action))
            .build(DatabaseBackend::Postgres)
            .to_string()
    }

    fn posts() -> TypeId {
        TypeId::of::<post::Entity>()
    }

    #[test]
    fn an_intersection_grants_an_entity_only_where_both_do() {
        let mut mine = crate::AbilityBuilder::new();
        mine.can(Action::Read, post::Entity);
        mine.can(Action::Read, widget::Entity);
        let mut theirs = crate::AbilityBuilder::new();
        theirs.can(Action::Read, post::Entity);
        theirs.can(Action::Delete, post::Entity);
        let both = held(mine).narrowed_to(&held(theirs));

        assert!(both.can_class(Action::Read, posts()));
        assert!(!both.can_class(Action::Read, TypeId::of::<widget::Entity>()));
        assert!(!both.can_class(Action::Delete, posts()));
        assert!(sql(&both, Action::Delete).contains("1 = 0"));
    }

    #[test]
    fn the_wildcard_meets_the_other_sides_action_and_nothing_more() {
        let mut managing = crate::AbilityBuilder::new();
        managing
            .can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        let mut reading = crate::AbilityBuilder::new();
        reading.can(Action::Read, post::Entity);
        let (managing, reading) = (held(managing), held(reading));

        for both in [
            managing.narrowed_to(&reading),
            reading.narrowed_to(&managing),
        ] {
            assert!(both.can_class(Action::Read, posts()));
            assert!(!both.can_class(Action::Delete, posts()));
            assert!(!both.can_class(Action::Manage, posts()));
            assert!(both.can::<post::Entity>(Action::Read, &a_post()));
            assert!(!both.can::<post::Entity>(
                Action::Read,
                &post::Model {
                    org_id: 8,
                    ..a_post()
                }
            ));
        }
    }

    #[test]
    fn an_intersection_admits_a_row_both_conditions_admit() {
        let mut in_org = crate::AbilityBuilder::new();
        in_org
            .can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        let mut titled = crate::AbilityBuilder::new();
        titled
            .can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::Title, "hello"));
        let both = held(in_org).narrowed_to(&held(titled));

        let read = |org_id, title: &str| {
            let row = post::Model {
                org_id,
                title: title.into(),
                ..a_post()
            };
            both.can::<post::Entity>(Action::Read, &row)
        };
        assert!(read(7, "hello"));
        assert!(!read(7, "other"));
        assert!(!read(8, "hello"));
        let filter = sql(&both, Action::Read);
        assert!(
            filter.contains(r#""org_id" = 7"#) && filter.contains(r#""title" = 'hello'"#),
            "{filter}"
        );
    }

    #[test]
    fn either_sides_denial_denies() {
        let mut reading = crate::AbilityBuilder::new();
        reading.can(Action::Read, post::Entity);
        let mut barred = crate::AbilityBuilder::new();
        barred.can(Action::Read, post::Entity);
        barred
            .cannot(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 8));
        let (reading, barred) = (held(reading), held(barred));

        for both in [reading.narrowed_to(&barred), barred.narrowed_to(&reading)] {
            assert!(both.can::<post::Entity>(Action::Read, &a_post()));
            assert!(!both.can::<post::Entity>(
                Action::Read,
                &post::Model {
                    org_id: 8,
                    ..a_post()
                }
            ));
            assert!(sql(&both, Action::Read).contains("NOT"));
        }
    }

    #[test]
    fn an_intersection_exposes_the_columns_both_expose() {
        let mut mine = crate::AbilityBuilder::new();
        mine.can(Action::Read, post::Entity)
            .fields([post::Column::Title, post::Column::OrgId]);
        let mut theirs = crate::AbilityBuilder::new();
        theirs
            .can(Action::Read, post::Entity)
            .fields([post::Column::Title, post::Column::Id]);
        let both = held(mine).narrowed_to(&held(theirs));

        assert_eq!(
            only(both.permitted_fields::<post::Entity>(Action::Read, &a_post())),
            Some(vec!["title"]),
        );
    }

    /// Whether a side shows a column by a grant the row decides or by one it cannot.
    #[test]
    fn a_row_shows_the_columns_each_side_shows_alone_and_no_other() {
        let mut mine = crate::AbilityBuilder::new();
        mine.can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::Id, 1));
        mine.can(Action::Read, post::Entity)
            .fields([post::Column::Id])
            .when(in_org(7));
        let mut theirs = crate::AbilityBuilder::new();
        theirs
            .can(Action::Read, post::Entity)
            .fields([post::Column::Id, post::Column::Title])
            .when(in_org(7));
        let mut decided = crate::AbilityBuilder::new();
        decided
            .can(Action::Read, post::Entity)
            .fields([post::Column::Id, post::Column::OrgId]);
        let mut two = crate::AbilityBuilder::new();
        two.can(Action::Read, post::Entity)
            .fields([post::Column::Id, post::Column::Title]);
        two.can(Action::Read, post::Entity)
            .fields([post::Column::Id]);
        let mut open = crate::AbilityBuilder::new();
        open.can(Action::Read, post::Entity)
            .fields([post::Column::Id]);
        open.can(Action::Read, post::Entity).when(in_org(7));
        let (mine, theirs) = (held(mine), held(theirs));
        let (decided, two, open) = (held(decided), held(two), held(open));

        let shown = |ability: &Ability| {
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post()))
        };
        assert_eq!(shown(&theirs), Some(vec!["id", "title"]));
        for (one, alone, together) in [
            (&mine, None, vec!["id", "title"]),
            (&decided, Some(vec!["id", "org_id"]), vec!["id"]),
            (&two, Some(vec!["id", "title"]), vec!["id", "title"]),
            (&open, Some(vec!["id"]), vec!["id"]),
        ] {
            assert_eq!(shown(one), alone);
            for both in [one.narrowed_to(&theirs), theirs.narrowed_to(one)] {
                assert_eq!(shown(&both).as_ref(), Some(&together));
            }
        }
    }

    /// The one grant of a side compares the row's `NULL`, which SQL admits by no other: the row
    /// a write answers is judged so too, and what the other side leaves undecided admits nothing.
    #[test]
    fn a_row_one_side_grants_nothing_of_is_refused_whatever_the_other_leaves_undecided() {
        let reading = |rule: fn(&mut crate::AbilityBuilder)| {
            let mut b = crate::AbilityBuilder::new();
            rule(&mut b);
            held(b)
        };
        let null = reading(|b| {
            b.can(Action::Read, post::Entity)
                .when(|p| p.eq(post::Column::ParentId, 1));
        });
        let undecided = reading(|b| drop(b.can(Action::Read, post::Entity).when(in_org(7))));
        let whole = reading(|b| drop(b.can(Action::Read, post::Entity)));

        let shown = |ability: &Ability| {
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post()))
        };
        let read = |ability: &Ability| {
            ability
                .evaluate::<post::Entity>(
                    Action::Read,
                    &a_post(),
                    Provenance::Loaded,
                    &nothing_invented,
                )
                .allowed
        };
        assert_eq!(shown(&null), Some(vec![]));
        for both in [
            null.narrowed_to(&undecided),
            undecided.narrowed_to(&null),
            null.narrowed_to(&whole).narrowed_to(&undecided),
        ] {
            assert!(!read(&both));
            assert_eq!(shown(&both), Some(vec![]));
        }
    }

    /// The first grant compares the row's `NULL`, so the read admits it by the second alone,
    /// whose columns it shows however often the rules are given.
    #[test]
    fn rules_given_twice_show_what_they_show_alone() {
        let replying = || {
            let mut b = crate::AbilityBuilder::new();
            b.can(Action::Read, post::Entity)
                .fields([post::Column::Id])
                .when(|p| p.eq(post::Column::ParentId, 1));
            b.can(Action::Read, post::Entity)
                .fields([post::Column::Id, post::Column::Title])
                .when(in_org(7));
            held(b)
        };
        let shown = |ability: &Ability| {
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post()))
        };
        let alone = replying();
        assert_eq!(shown(&alone), Some(vec!["id", "title"]));
        let given_again = alone.narrowed_to(&replying());
        assert_eq!(shown(&given_again), shown(&alone));
        assert_eq!(sql(&given_again, Action::Read), sql(&alone, Action::Read));
    }

    #[test]
    fn a_relation_one_side_cannot_decide_stays_undecided_on_a_pushed_row() {
        let mut related = crate::AbilityBuilder::new();
        related.can(Action::Read, post::Entity).when(in_org(7));
        let mut in_org = crate::AbilityBuilder::new();
        in_org
            .can(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        let both = held(related).narrowed_to(&held(in_org));

        let verdict = |provenance| {
            both.evaluate::<post::Entity>(Action::Read, &a_post(), provenance, &nothing_invented)
                .allowed
        };
        assert!(verdict(Provenance::Loaded), "the read's SQL applied both");
        assert!(!verdict(Provenance::Pushed), "no read applied the relation");
    }

    #[test]
    fn an_intersection_pins_what_either_side_pins_unless_they_disagree() {
        let creating = |column: post::Column, value: sea_orm::Value| {
            let mut b = crate::AbilityBuilder::new();
            b.can(Action::Create, post::Entity)
                .when(move |p| p.eq(column, value));
            held(b)
        };
        let in_org = creating(post::Column::OrgId, 7.into());

        assert_eq!(
            pins(&in_org.narrowed_to(&creating(post::Column::Title, "draft".into()))),
            [org(7), ("title", "draft".into())],
        );
        assert_eq!(
            pins(&in_org.narrowed_to(&creating(post::Column::OrgId, 8.into()))),
            []
        );
    }

    #[test]
    fn an_action_one_side_grants_nothing_of_pins_nothing() {
        let writing = |action: Action| {
            let mut b = crate::AbilityBuilder::new();
            b.can(action, post::Entity)
                .when(|p| p.eq(post::Column::OrgId, 7));
            held(b)
        };
        let (creating, reading) = (writing(Action::Create), writing(Action::Read));
        for both in [
            creating.narrowed_to(&reading),
            reading.narrowed_to(&creating),
        ] {
            assert_eq!(pins(&both), []);
            assert_eq!(pins_for(&both, Action::Manage), []);
        }
        let both = creating.narrowed_to(&writing(Action::Manage));
        assert_eq!(pins(&both), [org(7)]);
        assert_eq!(pins_for(&both, Action::Manage), [org(7)]);
    }

    #[test]
    fn a_visitor_on_either_side_is_a_visitor() {
        let caller = held(crate::AbilityBuilder::new());
        let visitor = Arc::new(crate::AbilityBuilder::new().build_visitor().unwrap());

        assert!(caller.narrowed_to(&visitor).is_visitor());
        assert!(visitor.narrowed_to(&caller).is_visitor());
        assert!(!caller.narrowed_to(&caller).is_visitor());
    }

    #[test]
    fn a_withheld_grant_is_named_only_where_the_other_side_grants() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut scoped = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        scoped
            .can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"));
        let scoped = held(scoped);
        let mut reading = crate::AbilityBuilder::new();
        reading.can(Action::Read, post::Entity);
        let nothing = held(crate::AbilityBuilder::new());

        assert_eq!(
            scoped
                .narrowed_to(&held(reading))
                .missing_scopes(Action::Read, posts()),
            [Scope::new("posts:read")],
        );
        assert!(
            scoped
                .narrowed_to(&nothing)
                .missing_scopes(Action::Read, posts())
                .is_empty(),
            "the scope alone would not grant it",
        );
    }

    /// What `rules` allows a credential carrying no scope.
    fn building(rules: impl FnOnce(&mut crate::AbilityBuilder)) -> Arc<Ability> {
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(Arc::new([])));
        rules(&mut b);
        held(b)
    }

    #[test]
    fn a_refusal_names_what_every_policy_refusing_lacks() {
        const READ: Scope = Scope::new("posts:read");
        const REVIEW: Scope = Scope::new("posts:review");
        const ALL: Scope = Scope::new("posts:all");
        let requiring = |scopes: &'static [Scope]| {
            building(move |b| {
                for &scope in scopes {
                    b.can(Action::Read, post::Entity).requires_scope(scope);
                }
            })
        };
        let named = |abilities: &[&Arc<Ability>]| {
            let (first, others) = abilities.split_first().unwrap();
            others
                .iter()
                .fold(Arc::clone(first), |all, other| all.narrowed_to(other))
                .missing_scopes(Action::Read, posts())
        };
        let (read, review) = (requiring(&[READ]), requiring(&[REVIEW]));
        let granting = building(|b| drop(b.can(Action::Read, post::Entity)));

        assert_eq!(named(&[&read, &review]), [READ, REVIEW]);
        assert_eq!(named(&[&read, &granting, &review]), [READ, REVIEW]);
        assert_eq!(
            named(&[&requiring(&[READ, ALL]), &requiring(&[REVIEW, ALL])]),
            [ALL],
            "one scope opening both is all a client asks for, and once",
        );

        let nothing = building(|_| {});
        let barred = building(|b| {
            b.can(Action::Read, post::Entity).requires_scope(REVIEW);
            b.cannot(Action::Read, post::Entity);
        });
        for closed in [&nothing, &barred] {
            for refused in [[&read, closed], [closed, &read]] {
                assert_eq!(named(&refused), [], "no scope opens what one refuses");
            }
        }
    }

    /// Reads the three posts whose ids start at `from`, by a grant each.
    fn three_from(from: i32) -> Arc<Ability> {
        building(|b| {
            for id in from..from + 3 {
                b.can(Action::Read, post::Entity)
                    .when(move |p| p.eq(post::Column::Id, id));
            }
        })
    }

    #[test]
    fn an_ability_narrowed_again_grows_by_what_each_narrowing_says() {
        let mut ability = three_from(1000);
        let lengths: [usize; 5] = std::array::from_fn(|step| {
            ability = ability.narrowed_to(&three_from(1100 + 100 * step as i32));
            sql(&ability, Action::Read).len()
        });
        let grown: Vec<usize> = lengths.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(
            grown.iter().all(|&step| step == grown[0]),
            "each narrowing adds its own three grants alone: {lengths:?}",
        );
    }

    /// Reads the post `id` alone.
    fn one(id: i32) -> Arc<Ability> {
        building(|b| {
            b.can(Action::Read, post::Entity)
                .when(move |p| p.eq(post::Column::Id, id));
        })
    }

    #[test]
    fn an_ability_narrowed_without_end_is_read_and_dropped_on_a_small_stack() {
        let narrowed_without_end = || {
            let ability = (0..1500).fold(one(1), |all, id| all.narrowed_to(&one(id)));

            assert!(ability.can_class(Action::Read, posts()));
            assert!(!ability.can::<post::Entity>(Action::Read, &a_post()));
            drop(ability.condition_for::<post::Entity>(Action::Read));
            drop(ability);
        };
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(narrowed_without_end)
            .expect("the thread starts")
            .join()
            .expect("the stack is enough");
    }

    #[test]
    fn three_policies_conditions_stand_side_by_side() {
        let reads = |ability: Arc<Ability>| ability.condition_for::<post::Entity>(Action::Read);

        assert_eq!(
            reads(one(1).narrowed_to(&one(2)).narrowed_to(&one(3))),
            Condition::all()
                .add(reads(one(1)))
                .add(reads(one(2)))
                .add(reads(one(3))),
        );
    }

    #[test]
    fn an_ability_given_rules_it_holds_is_itself() {
        let (one, two, three) = (three_from(1000), three_from(1100), three_from(1200));
        let both = one.narrowed_to(&two);

        for given in [&one, &two, &both, &three_from(1000), &three_from(1100)] {
            assert!(Arc::ptr_eq(&both, &both.narrowed_to(given)));
        }
        assert!(Arc::ptr_eq(
            &both,
            &both.narrowed_to(&two.narrowed_to(&one))
        ));

        let shared = both.narrowed_to(&two.narrowed_to(&three));
        assert!(!Arc::ptr_eq(&both, &shared));
        assert_eq!(
            sql(&shared, Action::Read),
            sql(&both.narrowed_to(&three), Action::Read),
            "the part it held already is not added again",
        );
    }

    /// The warn is one an operator acts on: a rule to rewrite, which another policy
    /// refusing the row as it stands makes no difference to.
    #[test]
    fn a_push_one_policy_refuses_plainly_files_no_undecidable_warn() {
        const UNDECIDABLE: &str = "an ability rule cannot be decided on a pushed value";
        let logs = nest_rs_testing::LogCapture::install();
        let undecided = building(|b| drop(b.can(Action::Delete, post::Entity).when(in_org(7))));
        let deleting = |id| {
            building(move |b| {
                b.can(Action::Delete, post::Entity)
                    .when(move |p| p.eq(post::Column::OrgId, id));
            })
        };
        let push = |ability: &Ability| {
            let pushed = Provenance::Pushed;
            ability
                .evaluate::<post::Entity>(Action::Delete, &a_post(), pushed, &nothing_invented)
                .allowed
        };

        let refusing = deleting(8);
        for both in [
            undecided.narrowed_to(&refusing),
            refusing.narrowed_to(&undecided),
        ] {
            assert!(!push(&both));
        }
        logs.expect_none(crate::TARGET, UNDECIDABLE);

        assert!(!push(&undecided.narrowed_to(&deleting(7))));
        logs.expect_one(crate::TARGET, UNDECIDABLE);
    }

    /// A `when` as a factory writes one; `None` is a grant no `when` narrows.
    type Shape = Option<fn(PredicateBuilder<post::Entity>) -> Predicate<post::Entity>>;

    /// Every shape a grant's narrowing takes, the ones admitting no row or
    /// every row without a column among them.
    fn shapes() -> [Shape; 13] {
        [
            None,
            Some(|p| p.all(Vec::new())),
            Some(|p| p.any(Vec::new())),
            Some(|p| p.not(p.all(Vec::new()))),
            Some(|p| p.not(p.any(Vec::new()))),
            Some(|p| p.eq(post::Column::OrgId, 7)),
            Some(|p| p.not(p.eq(post::Column::OrgId, 7))),
            Some(|p| p.is_in(post::Column::OrgId, [7, 8])),
            Some(|p| p.is_in(post::Column::OrgId, Vec::<i32>::new())),
            Some(|p| p.ne(post::Column::Title, "hello")),
            Some(|p| p.gt(post::Column::Id, 1)),
            Some(|p| p.is_null(post::Column::ParentId)),
            Some(|p| {
                p.any([
                    p.eq(post::Column::OrgId, 8),
                    p.eq(post::Column::Title, "hello"),
                ])
            }),
        ]
    }

    /// An ability granting `Read` on posts where `shape` admits the row.
    fn reading_where(shape: Shape) -> Arc<Ability> {
        let mut b = crate::AbilityBuilder::new();
        match shape {
            Some(shape) => {
                b.can(Action::Read, post::Entity).when(shape);
            }
            None => {
                b.can(Action::Read, post::Entity);
            }
        }
        held(b)
    }

    #[test]
    fn an_intersection_keeps_a_grant_admitting_no_row_admitting_none() {
        let in_org = reading_where(Some(|p| p.eq(post::Column::OrgId, 7)));
        let every = reading_where(None);
        for nothing in [
            reading_where(Some(|p| p.any(Vec::new()))),
            reading_where(Some(|p| p.not(p.all(Vec::new())))),
        ] {
            for wider in [&in_org, &every] {
                for both in [nothing.narrowed_to(wider), wider.narrowed_to(&nothing)] {
                    assert!(!both.can::<post::Entity>(Action::Read, &a_post()));
                    let filter = sql(&both, Action::Read);
                    assert!(
                        filter.contains("FALSE") || filter.contains("NOT TRUE"),
                        "the intersection reads rows its caller's grant admits none of: {filter}",
                    );
                }
            }
        }
    }

    #[test]
    fn an_intersection_reads_as_both_filters_on_one_query() {
        use sea_orm::{DatabaseBackend, QueryFilter, QueryTrait};
        let rows = [
            a_post(),
            post::Model {
                org_id: 8,
                ..a_post()
            },
            post::Model {
                id: 2,
                title: "other".into(),
                parent_id: Some(1),
                ..a_post()
            },
        ];
        for mine in shapes().map(reading_where) {
            for theirs in shapes().map(reading_where) {
                let both = mine.narrowed_to(&theirs);
                if !Arc::ptr_eq(&both, &mine) {
                    let chained = post::Entity::find()
                        .filter(mine.condition_for::<post::Entity>(Action::Read))
                        .filter(theirs.condition_for::<post::Entity>(Action::Read))
                        .build(DatabaseBackend::Postgres)
                        .to_string();
                    assert_eq!(sql(&both, Action::Read), chained);
                }
                for row in &rows {
                    let can = |ability: &Ability| ability.can::<post::Entity>(Action::Read, row);
                    assert_eq!(can(&both), can(&mine) && can(&theirs), "{row:?}");
                }
            }
        }
    }

    /// CASL's canonical shape: an org-wide `Manage`, its `Create` clawed back.
    fn managing_but_creating() -> crate::AbilityBuilder {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.cannot(Action::Create, post::Entity);
        b
    }

    #[test]
    fn a_denial_no_when_narrows_refuses_its_action_at_the_class_gate() {
        let ability = managing_but_creating().build().unwrap();

        assert!(!ability.can_class(Action::Create, posts()));
        assert!(
            ability.can_class(Action::Read, posts()),
            "a denial of one action leaves the wildcard's others",
        );
        assert!(ability.can_class(Action::Update, posts()));
    }

    #[test]
    fn a_denial_of_the_wildcard_refuses_every_action() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity);
        b.can(Action::Read, post::Entity);
        b.cannot(Action::Manage, post::Entity);
        let ability = b.build().unwrap();

        for action in [
            Action::Read,
            Action::Create,
            Action::Update,
            Action::Delete,
            Action::Manage,
        ] {
            assert!(!ability.can_class(action, posts()), "{action:?}");
        }
    }

    #[test]
    fn a_denial_a_when_narrows_leaves_the_class_gate_optimistic() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity);
        b.cannot(Action::Create, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 9));
        let ability = b.build().unwrap();

        assert!(
            ability.can_class(Action::Create, posts()),
            "the rows decide a conditional denial, in SQL and on the model",
        );
    }

    /// A `when` that holds for every row by construction narrows nothing: the
    /// denial bars the class as one with no `when` does.
    #[test]
    fn a_denial_whose_when_holds_for_every_row_refuses_at_the_class_gate() {
        type Rows = fn(PredicateBuilder<post::Entity>) -> crate::Predicate<post::Entity>;
        let every_row: [(&str, Rows); 5] = [
            ("an empty conjunction", |p| p.all([])),
            ("the unconditional predicate", |_| crate::Predicate::Always),
            ("a disjunction holding one", |p| {
                p.any([p.eq(post::Column::OrgId, 9), p.all([])])
            }),
            ("a conjunction of them", |p| {
                p.all([p.all([]), p.any([p.all([])])])
            }),
            ("the negation of an empty disjunction", |p| p.not(p.any([]))),
        ];
        for (shape, rows) in every_row {
            let mut b = crate::AbilityBuilder::new();
            b.can(Action::Manage, post::Entity);
            b.cannot(Action::Create, post::Entity).when(rows);
            let ability = b.build().unwrap();

            assert!(!ability.can_class(Action::Create, posts()), "{shape}");
            assert!(ability.can_class(Action::Read, posts()), "{shape}");
        }
    }

    #[test]
    fn a_denial_whose_when_still_reads_a_column_stays_conditional() {
        type Rows = fn(PredicateBuilder<post::Entity>) -> crate::Predicate<post::Entity>;
        let some_rows: [Rows; 3] = [
            |p| p.all([p.all([]), p.eq(post::Column::OrgId, 9)]),
            |p| p.any([p.any([]), p.eq(post::Column::OrgId, 9)]),
            |p| p.not(p.eq(post::Column::OrgId, 9)),
        ];
        for rows in some_rows {
            let mut b = crate::AbilityBuilder::new();
            b.can(Action::Manage, post::Entity);
            b.cannot(Action::Create, post::Entity).when(rows);
            let ability = b.build().unwrap();

            assert!(ability.can_class(Action::Create, posts()));
        }
    }

    #[test]
    fn a_denial_on_another_entity_refuses_nothing_here() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity);
        b.cannot(Action::Read, widget::Entity);
        let ability = b.build().unwrap();

        assert!(ability.can_class(Action::Read, posts()));
    }

    #[test]
    fn no_scope_lifts_a_denial_so_none_is_named() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Create, post::Entity)
            .requires_scope(Scope::new("posts:write"));
        b.cannot(Action::Create, post::Entity);
        let ability = b.build().unwrap();

        assert!(!ability.can_class(Action::Create, posts()));
        assert!(
            ability.missing_scopes(Action::Create, posts()).is_empty(),
            "a wider token would be refused all the same",
        );
    }

    #[test]
    fn a_denial_of_any_action_refuses_a_site_gated_on_manage() {
        for denied in Action::CONCRETE {
            let mut b = crate::AbilityBuilder::new();
            b.can(Action::Manage, post::Entity);
            b.cannot(denied, post::Entity);
            let ability = b.build().unwrap();

            assert!(!ability.can_class(Action::Manage, posts()), "{denied:?}");
            assert!(
                ability.denied_outright(Action::Manage, posts()),
                "{denied:?}: the refusal is the denial's, which no scope lifts",
            );
            assert!(ability.missing_scopes(Action::Manage, posts()).is_empty());
            assert!(!ability.can::<post::Entity>(Action::Manage, &a_post()));
            for other in Action::CONCRETE {
                assert_eq!(
                    ability.can_class(other, posts()),
                    other != denied,
                    "{denied:?} leaves {other:?} as it was",
                );
            }
        }
    }

    #[test]
    fn a_grant_of_every_action_passes_a_site_gated_on_manage_and_three_do_not() {
        let mut b = crate::AbilityBuilder::new();
        for action in Action::CONCRETE {
            b.can(action, post::Entity);
        }
        let every = b.build().unwrap();
        assert!(every.can_class(Action::Manage, posts()));
        assert!(every.can::<post::Entity>(Action::Manage, &a_post()));

        for absent in Action::CONCRETE {
            let mut b = crate::AbilityBuilder::new();
            for action in Action::CONCRETE {
                if action != absent {
                    b.can(action, post::Entity);
                }
            }
            let ability = b.build().unwrap();

            assert!(!ability.can_class(Action::Manage, posts()), "{absent:?}");
            assert!(!ability.can::<post::Entity>(Action::Manage, &a_post()));
            assert!(
                sql(&ability, Action::Manage).contains("1 = 0"),
                "{absent:?}: no grant, no row",
            );
        }
    }

    #[test]
    fn the_wildcards_rules_alone_read_as_one_condition_at_a_site_gated_on_manage() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.cannot(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::Title, "draft"));
        let ability = b.build().unwrap();

        let rendered = sql(&ability, Action::Manage);
        assert_eq!(rendered, sql(&ability, Action::Read));
        assert_eq!(
            rendered.matches(r#""org_id" = 7"#).count(),
            1,
            "one condition, not four: {rendered}",
        );
    }

    #[test]
    fn a_site_gated_on_manage_conjoins_the_condition_of_every_action() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.can(Action::Update, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 8));
        b.cannot(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::Title, "draft"));
        b.cannot(Action::Delete, post::Entity)
            .when(|p| p.eq(post::Column::Title, "pinned"));
        let ability = b.build().unwrap();

        let rendered = sql(&ability, Action::Manage);
        assert!(
            rendered.ends_with(concat!(
                r#"WHERE "posts"."org_id" = 7 AND (NOT "posts"."title" = 'draft')"#,
                r#" AND "posts"."org_id" = 7"#,
                r#" AND ("posts"."org_id" = 8 OR "posts"."org_id" = 7)"#,
                r#" AND ("posts"."org_id" = 7 AND (NOT "posts"."title" = 'pinned'))"#,
            )),
            "`Read`, `Create`, `Update` and `Delete`, each with its wildcard: {rendered}",
        );

        let (mine, draft, pinned, elsewhere) = (
            a_post(),
            post::Model {
                title: "draft".into(),
                ..a_post()
            },
            post::Model {
                title: "pinned".into(),
                ..a_post()
            },
            post::Model {
                org_id: 8,
                ..a_post()
            },
        );
        assert!(ability.can::<post::Entity>(Action::Manage, &mine));
        assert!(
            !ability.can::<post::Entity>(Action::Manage, &draft),
            "`Read` refuses it"
        );
        assert!(
            !ability.can::<post::Entity>(Action::Manage, &pinned),
            "`Delete` refuses it",
        );
        assert!(
            !ability.can::<post::Entity>(Action::Manage, &elsewhere),
            "only `Update` admits it",
        );
    }

    #[test]
    fn the_instance_check_of_manage_holds_every_action_to_the_row() {
        let mut b = crate::AbilityBuilder::new();
        for (action, org) in [
            (Action::Read, 7),
            (Action::Create, 7),
            (Action::Update, 7),
            (Action::Delete, 8),
        ] {
            b.can(action, post::Entity)
                .when(move |p| p.eq(post::Column::OrgId, org));
        }
        let ability = b.build().unwrap();

        assert!(ability.can_class(Action::Manage, posts()));
        assert!(ability.can::<post::Entity>(Action::Read, &a_post()));
        assert!(!ability.can::<post::Entity>(Action::Manage, &a_post()));
    }

    #[test]
    fn a_reply_at_a_site_gated_on_manage_shows_what_the_caller_may_read() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .fields([post::Column::Id]);
        b.can(Action::Read, post::Entity)
            .fields([post::Column::Id, post::Column::Title]);
        b.can(Action::Update, post::Entity)
            .fields([post::Column::OrgId]);
        let ability = b.build().unwrap();

        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Manage, &a_post())),
            Some(vec!["id", "title"]),
            "`Read`'s fields, the wildcard's among them, and never `Update`'s",
        );
    }

    #[test]
    fn a_row_read_refuses_is_refused_a_reply_at_a_site_gated_on_manage() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity);
        b.cannot(Action::Read, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        let ability = b.build().unwrap();

        for provenance in [Provenance::Loaded, Provenance::Pushed] {
            let allowed = |org_id| {
                let row = post::Model { org_id, ..a_post() };
                ability
                    .evaluate::<post::Entity>(Action::Manage, &row, provenance, &nothing_invented)
                    .allowed
            };
            assert!(!allowed(7));
            assert!(allowed(8));
        }
    }

    #[test]
    fn a_site_gated_on_manage_pins_what_every_action_pins() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(|p| p.eq(post::Column::OrgId, 7));
        b.can(Action::Update, post::Entity)
            .when(|p| p.eq(post::Column::Title, "pinned"));
        assert_eq!(
            pins_for(&b.build().unwrap(), Action::Manage),
            [org(7), ("title", sea_orm::Value::from("pinned"))],
        );

        let mut b = crate::AbilityBuilder::new();
        for (action, org) in [
            (Action::Read, 7),
            (Action::Create, 8),
            (Action::Update, 7),
            (Action::Delete, 7),
        ] {
            b.can(action, post::Entity)
                .when(move |p| p.eq(post::Column::OrgId, org));
        }
        assert!(
            pins_for(&b.build().unwrap(), Action::Manage).is_empty(),
            "two actions pinning it apart: no row holds both, and the re-check says so",
        );
    }

    #[test]
    fn the_wildcards_withheld_grant_alone_answers_a_site_gated_on_manage() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"));
        b.can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:admin"));
        let ability = b.build().unwrap();

        assert!(!ability.can_class(Action::Manage, posts()));
        assert_eq!(
            ability.missing_scopes(Action::Manage, posts()),
            [Scope::new("posts:admin")],
            "it opens all four at once, so nothing else is needed",
        );
    }

    #[test]
    fn an_actions_own_scope_answers_a_site_gated_on_manage_when_it_asks_no_more() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        for action in [Action::Read, Action::Create, Action::Update] {
            b.can(action, post::Entity);
        }
        b.can(Action::Delete, post::Entity)
            .requires_scope(Scope::new("posts:purge"));
        b.can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:admin"));
        let ability = b.build().unwrap();

        assert!(!ability.can_class(Action::Manage, posts()));
        assert_eq!(
            ability.missing_scopes(Action::Manage, posts()),
            [Scope::new("posts:purge")],
            "`Delete` is all it lacks, and the wildcard's grant is the wider of the two",
        );
    }

    #[test]
    fn a_site_gated_on_manage_names_what_each_refused_action_lacks() {
        let granted: std::sync::Arc<[String]> = vec!["posts:read".to_owned()].into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"));
        b.can(Action::Create, post::Entity)
            .requires_scope(Scope::new("posts:write"));
        b.can(Action::Update, post::Entity)
            .requires_scope(Scope::new("posts:write"));
        b.can(Action::Delete, post::Entity)
            .requires_scope(Scope::new("posts:purge"));
        let ability = b.build().unwrap();

        assert!(!ability.can_class(Action::Manage, posts()));
        assert_eq!(
            ability.missing_scopes(Action::Manage, posts()),
            [Scope::new("posts:write"), Scope::new("posts:purge")],
            "each needed, together sufficient, none twice, none already held",
        );
    }

    /// Two grants may open one action — `posts:read`, or `posts:write`, which a token
    /// writing posts reads them with — and the set lifting every action is the
    /// smallest across those choices, not the union of each action's first.
    #[test]
    fn a_site_gated_on_manage_names_the_smallest_set_lifting_every_action() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        for action in [Action::Create, Action::Delete] {
            b.can(action, post::Entity);
        }
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"));
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:write"));
        b.can(Action::Update, post::Entity)
            .requires_scope(Scope::new("posts:write"));
        let ability = b.build().unwrap();

        assert!(!ability.can_class(Action::Manage, posts()));
        assert_eq!(
            ability.missing_scopes(Action::Manage, posts()),
            [Scope::new("posts:write")],
            "`posts:write` alone opens `Read` and `Update`",
        );
    }

    /// However many grants a factory declares, the refusal pays a bounded search, and
    /// what it names past the bound still lifts every action.
    #[test]
    fn a_cover_search_past_its_bound_keeps_a_set_lifting_every_choice() {
        let per_action: Vec<Vec<Vec<Scope>>> = Vec::from_fn(4, |action| {
            (0..40)
                .map(|at| vec![Scope::new(format!("a{action}:{at}").leak())])
                .chain([vec![Scope::new("shared")]])
                .collect()
        });
        let choices: Vec<Vec<&[Scope]>> = per_action
            .iter()
            .map(|grants| grants.iter().map(Vec::as_slice).collect())
            .collect();
        let named = smallest_cover(&choices);
        for grants in &choices {
            assert!(
                grants
                    .iter()
                    .any(|grant| grant.iter().all(|scope| named.contains(scope))),
                "{named:?}",
            );
        }
        assert_eq!(
            named,
            ["a0:0", "a1:0", "a2:0", "a3:0"].map(Scope::new),
            "the bound met before the last grants, so each action's first stands",
        );
    }

    /// Its own grants outlast the search's bound before the wildcard's is reached, and the
    /// wildcard's still opens them all, alone or under a second policy lacking the same.
    #[test]
    fn a_site_gated_on_manage_names_the_wildcard_s_scope_however_many_grants_stand_before() {
        let scoped = |granting: Option<Action>| {
            let granted: std::sync::Arc<[String]> = Vec::new().into();
            let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
            for (action, grant) in Action::CONCRETE
                .into_iter()
                .zip(0..)
                .flat_map(|(action, at)| {
                    (0..20).map(move |grant| (action, format!("own:{at}:{grant}")))
                })
            {
                b.can(action, post::Entity)
                    .requires_scope(Scope::new(Box::leak(grant.into_boxed_str())));
            }
            b.can(Action::Manage, post::Entity)
                .requires_scope(Scope::new("admin"));
            if let Some(action) = granting {
                b.can(action, post::Entity);
            }
            held(b)
        };
        let alone = scoped(None);
        assert_eq!(
            alone.missing_scopes(Action::Manage, posts()),
            [Scope::new("admin")]
        );

        let both = alone.narrowed_to(&scoped(Some(Action::Read)));
        assert_eq!(
            both.missing_scopes(Action::Manage, posts()),
            [Scope::new("admin")]
        );
    }

    #[test]
    fn two_policies_name_an_action_s_grant_of_one_and_the_wildcard_s_of_the_other() {
        let withholding = |own: &[&'static str], wildcard: &[&'static str]| {
            let granted: std::sync::Arc<[String]> = Vec::new().into();
            let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
            for (action, scopes) in [(Action::Read, own), (Action::Manage, wildcard)] {
                let mut grant = b.can(action, post::Entity);
                for &scope in scopes {
                    grant = grant.requires_scope(Scope::new(scope));
                }
            }
            held(b)
        };
        let both = withholding(&["posts:read"], &["posts:admin", "org:admin"])
            .narrowed_to(&withholding(&["blog:read", "blog:member"], &["blog:admin"]));

        assert_eq!(
            both.missing_scopes(Action::Read, posts()),
            ["posts:read", "blog:admin"].map(Scope::new),
        );
    }

    /// The wildcard's grants are choices too, each opening all four: a later one
    /// asking for less answers.
    #[test]
    fn a_site_gated_on_manage_weighs_every_grant_of_the_wildcard() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:admin"))
            .requires_scope(Scope::new("org:admin"));
        b.can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:owner"));
        let ability = b.build().unwrap();

        assert_eq!(
            ability.missing_scopes(Action::Manage, posts()),
            [Scope::new("posts:owner")]
        );
    }

    /// One action's set is its smallest too: the narrowest grant asks for least, its
    /// own before the wildcard's when both ask as much.
    #[test]
    fn an_actions_missing_scopes_are_its_smallest_set() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"))
            .requires_scope(Scope::new("org:member"));
        b.can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:admin"));
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:write"));
        let ability = b.build().unwrap();

        assert_eq!(
            ability.missing_scopes(Action::Read, posts()),
            [Scope::new("posts:write")]
        );
    }

    #[test]
    fn no_scope_answers_a_site_gated_on_manage_an_action_no_grant_opens() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut b = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        b.can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"));
        let ability = b.build().unwrap();

        assert!(!ability.can_class(Action::Manage, posts()));
        assert!(
            ability.missing_scopes(Action::Manage, posts()).is_empty(),
            "a wider token would be refused all the same",
        );
    }

    /// A credential withheld the wildcard's grant for `posts:admin`, intersected
    /// with the ability `grants` builds.
    fn withheld_beside(grants: fn(&mut crate::AbilityBuilder)) -> Arc<Ability> {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut scoped = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        scoped
            .can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:admin"));
        let mut beside = crate::AbilityBuilder::new();
        grants(&mut beside);
        held(scoped).narrowed_to(&held(beside))
    }

    #[test]
    fn a_withheld_wildcard_is_named_for_each_action_the_other_side_grants() {
        let both = withheld_beside(|b| {
            b.can(Action::Read, post::Entity);
        });
        assert_eq!(
            both.missing_scopes(Action::Read, posts()),
            [Scope::new("posts:admin")]
        );
        assert!(
            both.missing_scopes(Action::Create, posts()).is_empty(),
            "the scope alone would not grant it",
        );
        assert!(
            both.missing_scopes(Action::Manage, posts()).is_empty(),
            "the scope alone opens `Read`, not every action",
        );

        let both = withheld_beside(|b| {
            for action in Action::CONCRETE {
                b.can(action, post::Entity);
            }
        });
        assert_eq!(
            both.missing_scopes(Action::Manage, posts()),
            [Scope::new("posts:admin")]
        );
        assert_eq!(
            both.missing_scopes(Action::Delete, posts()),
            [Scope::new("posts:admin")]
        );

        let both = withheld_beside(|b| {
            b.can(Action::Manage, post::Entity);
            b.cannot(Action::Read, post::Entity);
        });
        assert_eq!(
            both.missing_scopes(Action::Create, posts()),
            [Scope::new("posts:admin")],
            "the other side's denial of `Read` leaves `Create` to the scope",
        );
        assert!(both.missing_scopes(Action::Read, posts()).is_empty());
        assert!(both.missing_scopes(Action::Manage, posts()).is_empty());
    }

    #[test]
    fn an_intersection_names_an_actions_own_grant_before_the_wildcards() {
        let granted: std::sync::Arc<[String]> = Vec::new().into();
        let mut scoped = crate::AbilityBuilder::new().with_granted_scopes(Some(granted));
        scoped
            .can(Action::Manage, post::Entity)
            .requires_scope(Scope::new("posts:admin"));
        scoped
            .can(Action::Read, post::Entity)
            .requires_scope(Scope::new("posts:read"));
        let mut reading = crate::AbilityBuilder::new();
        reading.can(Action::Read, post::Entity);
        let both = held(scoped).narrowed_to(&held(reading));

        assert_eq!(
            both.missing_scopes(Action::Read, posts()),
            [Scope::new("posts:read")]
        );
    }

    #[test]
    fn an_intersection_keeps_a_denial_no_when_narrows_whole() {
        let mut reading = crate::AbilityBuilder::new();
        reading.can(Action::Manage, post::Entity);
        let (reading, barred) = (held(reading), held(managing_but_creating()));

        for both in [reading.narrowed_to(&barred), barred.narrowed_to(&reading)] {
            assert!(!both.can_class(Action::Create, posts()));
            assert!(both.can_class(Action::Update, posts()));
        }
    }

    /// What `condition` renders in a `WHERE`.
    fn where_of(condition: Condition) -> String {
        use sea_orm::{DatabaseBackend, QueryFilter, QueryTrait};
        let sql = post::Entity::find()
            .filter(condition)
            .build(DatabaseBackend::Postgres)
            .to_string();
        sql.split_once(" WHERE ")
            .map_or_default(|(_, condition)| condition.to_owned())
    }

    /// The `WHERE` a write of `columns` runs under.
    fn write_scope(ability: &Ability, action: Action, columns: &[post::Column]) -> String {
        where_of(
            ability
                .condition_for_columns::<post::Entity>(action, columns)
                .expect("a grant permits each column"),
        )
    }

    fn in_org_id(
        org: i32,
    ) -> impl FnOnce(PredicateBuilder<post::Entity>) -> Predicate<post::Entity> {
        move |p| p.eq(post::Column::OrgId, org)
    }

    #[test]
    fn a_write_no_grant_narrows_is_held_to_its_actions_condition_alone() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity).when(in_org_id(7));
        b.can(Action::Update, post::Entity).when(in_org_id(8));
        b.cannot(Action::Update, post::Entity)
            .when(|p| p.eq(post::Column::Title, "locked"));
        let ability = b.build().unwrap();

        assert!(ability.grants_every_column(Action::Update, posts()));
        let columns = [post::Column::Title, post::Column::ParentId];
        assert_eq!(
            write_scope(&ability, Action::Update, &columns),
            sql(&ability, Action::Update)
                .split_once(" WHERE ")
                .unwrap()
                .1,
        );
    }

    #[test]
    fn a_write_setting_nothing_is_held_to_its_actions_condition_alone() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        let ability = b.build().unwrap();

        assert!(!ability.grants_every_column(Action::Update, posts()));
        assert_eq!(
            write_scope(&ability, Action::Update, &[]),
            r#""posts"."org_id" = 7"#,
            "never every row, for want of a column to hold it to",
        );
    }

    #[test]
    fn no_grant_of_an_entity_narrows_nothing_and_opens_nothing() {
        let ability = crate::AbilityBuilder::new().build().unwrap();

        assert!(!ability.grants_every_column(Action::Update, posts()));
        assert_eq!(write_scope(&ability, Action::Update, &[]), "1 = 0");
        let refused = ability
            .condition_for_columns::<post::Entity>(Action::Update, &[post::Column::Title])
            .unwrap_err();
        assert_eq!(refused.columns, ["title"]);
    }

    #[test]
    fn a_column_no_grant_permits_is_refused_by_name_each_of_them() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        let ability = b.build().unwrap();

        let refused = ability
            .condition_for_columns::<post::Entity>(
                Action::Update,
                &[
                    post::Column::OrgId,
                    post::Column::Title,
                    post::Column::ParentId,
                ],
            )
            .unwrap_err();

        assert_eq!(refused.columns, ["org_id", "parent_id"]);
        assert_eq!(
            refused.to_string(),
            "no grant permits writing org_id, parent_id"
        );
    }

    /// As a wire row's judgement reads its columns off the union of the grants it
    /// meets, a write needs a grant the row meets for each column, never one for them all.
    #[test]
    fn two_grants_permitting_different_columns_conjoin_on_the_row() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        b.can(Action::Update, post::Entity)
            .when(in_org_id(8))
            .fields([post::Column::ParentId]);
        let ability = b.build().unwrap();

        assert_eq!(
            write_scope(&ability, Action::Update, &[post::Column::Title]),
            r#""posts"."org_id" = 7"#,
        );
        assert_eq!(
            write_scope(&ability, Action::Update, &[post::Column::ParentId]),
            r#""posts"."org_id" = 8"#,
        );
        assert_eq!(
            write_scope(
                &ability,
                Action::Update,
                &[post::Column::Title, post::Column::ParentId],
            ),
            r#""posts"."org_id" = 7 AND "posts"."org_id" = 8"#,
        );
    }

    #[test]
    fn a_grant_with_no_field_list_permits_every_column_on_the_rows_it_meets() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        b.can(Action::Update, post::Entity).when(in_org_id(8));
        let ability = b.build().unwrap();

        assert_eq!(
            write_scope(&ability, Action::Update, &[post::Column::Title]),
            r#""posts"."org_id" = 7 OR "posts"."org_id" = 8"#,
            "either grant permits it",
        );
        assert_eq!(
            write_scope(&ability, Action::Update, &[post::Column::ParentId]),
            r#""posts"."org_id" = 8"#,
            "only the wider grant does",
        );
    }

    #[test]
    fn two_columns_one_grant_permits_are_one_clause() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title, post::Column::ParentId]);
        let ability = b.build().unwrap();

        assert_eq!(
            write_scope(
                &ability,
                Action::Update,
                &[post::Column::Title, post::Column::ParentId],
            ),
            r#""posts"."org_id" = 7"#,
        );
    }

    #[test]
    fn a_denial_holds_over_a_write_a_grant_permits() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        b.cannot(Action::Update, post::Entity)
            .when(|p| p.eq(post::Column::Title, "locked"));
        let ability = b.build().unwrap();

        assert_eq!(
            write_scope(&ability, Action::Update, &[post::Column::Title]),
            r#""posts"."org_id" = 7 AND (NOT "posts"."title" = 'locked')"#,
        );
    }

    #[test]
    fn a_relational_grant_is_decided_in_the_statement() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, post::Entity)
            .when(in_org(7))
            .fields([post::Column::Title]);
        let ability = b.build().unwrap();

        let scope = write_scope(&ability, Action::Update, &[post::Column::Title]);
        assert!(
            scope.contains(r#"SELECT"#) && scope.contains(r#""orgs""#),
            "{scope}"
        );
    }

    /// `Manage` is every action, so a list on it limits a write as it does a read.
    #[test]
    fn a_wildcards_field_list_limits_a_write_and_an_actions_own_grant_widens_it() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        let narrowed = b.build().unwrap();

        assert!(!narrowed.grants_every_column(Action::Update, posts()));
        let refused = narrowed
            .condition_for_columns::<post::Entity>(Action::Update, &[post::Column::ParentId])
            .unwrap_err();
        assert_eq!(refused.columns, ["parent_id"]);

        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity)
            .when(in_org_id(7))
            .fields([post::Column::Title]);
        b.can(Action::Update, post::Entity).when(in_org_id(8));
        let widened = b.build().unwrap();

        assert_eq!(
            write_scope(&widened, Action::Update, &[post::Column::ParentId]),
            r#""posts"."org_id" = 8"#,
        );
    }

    /// A write's reply reads that write's grant, so `Read`'s list narrows nothing
    /// there: a write with no list of its own ships every exposed column.
    #[test]
    fn a_writes_reply_reads_its_own_grant_never_reads() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity).fields([post::Column::Id]);
        b.can(Action::Update, post::Entity);
        let ability = b.build().unwrap();

        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Update, &a_post())),
            None,
        );
        assert_eq!(
            only(ability.permitted_fields::<post::Entity>(Action::Read, &a_post())),
            Some(vec!["id"]),
        );
    }

    /// `Manage` is every action, as on `can_class`: an action narrowed, or one no
    /// grant opens, answers for the site, and each action's own answer stands.
    #[test]
    fn every_column_at_a_manage_site_is_every_actions() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity).when(in_org_id(7));
        b.can(Action::Update, post::Entity)
            .when(in_org_id(8))
            .fields([post::Column::Title]);
        let one_narrowed = b.build().unwrap();
        assert!(!one_narrowed.grants_every_column(Action::Manage, posts()));
        assert!(!one_narrowed.grants_every_column(Action::Update, posts()));
        assert!(one_narrowed.grants_every_column(Action::Read, posts()));

        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Manage, post::Entity);
        let wildcard_alone = b.build().unwrap();
        assert!(wildcard_alone.grants_every_column(Action::Manage, posts()));
        assert!(wildcard_alone.grants_every_column(Action::Update, posts()));

        let mut b = crate::AbilityBuilder::new();
        for action in Action::CONCRETE {
            b.can(action, post::Entity);
        }
        assert!(
            b.build()
                .unwrap()
                .grants_every_column(Action::Manage, posts())
        );

        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity);
        let one_opened = b.build().unwrap();
        assert!(!one_opened.grants_every_column(Action::Manage, posts()));
        assert!(one_opened.grants_every_column(Action::Read, posts()));
    }

    #[test]
    fn a_site_gated_on_manage_conjoins_every_actions_columns() {
        let mut b = crate::AbilityBuilder::new();
        for action in [Action::Read, Action::Create, Action::Delete] {
            b.can(action, post::Entity).when(in_org_id(7));
        }
        b.can(Action::Update, post::Entity)
            .when(in_org_id(8))
            .fields([post::Column::Title]);
        let ability = b.build().unwrap();

        let refused = ability
            .condition_for_columns::<post::Entity>(Action::Manage, &[post::Column::ParentId])
            .unwrap_err();
        assert_eq!(refused.columns, ["parent_id"], "`Update` withholds it");

        let scope = write_scope(&ability, Action::Manage, &[post::Column::Title]);
        assert!(
            scope.contains(r#""posts"."org_id" = 7"#) && scope.contains(r#""posts"."org_id" = 8"#),
            "{scope}",
        );
    }

    #[test]
    fn a_site_gated_on_manage_names_each_column_an_action_refuses_in_the_order_asked() {
        use post::Column::{Id, OrgId, ParentId, Title};
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Read, post::Entity);
        b.can(Action::Create, post::Entity).fields([Title, OrgId]);
        b.can(Action::Update, post::Entity)
            .fields([Title, ParentId, Id]);
        b.can(Action::Delete, post::Entity);

        let refused = b
            .build()
            .unwrap()
            .condition_for_columns::<post::Entity>(Action::Manage, &[OrgId, ParentId, Title, Id])
            .unwrap_err();
        assert_eq!(refused.columns, ["org_id", "parent_id", "id"]);
    }

    /// `with_ability` narrows: what either side withholds stays withheld.
    #[test]
    fn an_intersection_writes_only_what_both_permit() {
        let mut wide = crate::AbilityBuilder::new();
        wide.can(Action::Update, post::Entity);
        let mut narrow = crate::AbilityBuilder::new();
        narrow
            .can(Action::Update, post::Entity)
            .fields([post::Column::Title]);
        let both = held(wide).narrowed_to(&held(narrow));

        assert!(!both.grants_every_column(Action::Update, posts()));
        let refused = both
            .condition_for_columns::<post::Entity>(Action::Update, &[post::Column::OrgId])
            .unwrap_err();
        assert_eq!(refused.columns, ["org_id"]);
        assert!(
            both.condition_for_columns::<post::Entity>(Action::Update, &[post::Column::Title])
                .is_ok()
        );
    }

    #[test]
    fn a_write_two_policies_refuse_names_each_column_either_does_in_the_order_asked() {
        use post::Column::{Id, OrgId, ParentId, Title};
        let updating = |columns: [post::Column; 2]| {
            building(|b| drop(b.can(Action::Update, post::Entity).fields(columns)))
        };
        let refused = updating([Title, ParentId])
            .narrowed_to(&updating([Title, Id]))
            .condition_for_columns::<post::Entity>(Action::Update, &[ParentId, Title, OrgId, Id])
            .unwrap_err();
        assert_eq!(refused.columns, ["parent_id", "org_id", "id"]);
    }

    /// One policy is enough, whichever holds it, and a grant says nothing of a column its
    /// `.fields` leaves out.
    #[test]
    fn a_write_is_outside_where_no_grant_of_one_policy_admits_what_it_sets() {
        use post::Column::{OrgId, Title};
        let of_org = |org: i32| {
            building(|b| {
                b.can(Action::Update, post::Entity)
                    .when(|p| p.eq(OrgId, org));
            })
        };
        let anywhere = building(|b| drop(b.can(Action::Update, post::Entity)));
        let outside = |ability: &Ability, chosen: &[post::Column], org: i32| {
            is_outside::<post::Entity>(ability, Action::Update, chosen, &|column| match column {
                OrgId => Some(org.into()),
                _ => None,
            })
        };

        assert!(outside(&of_org(7), &[OrgId], 8));
        assert!(!outside(&of_org(7), &[OrgId], 7));
        assert!(!outside(&anywhere, &[OrgId], 8));
        for both in [
            of_org(7).narrowed_to(&anywhere),
            anywhere.narrowed_to(&of_org(7)),
        ] {
            assert!(outside(&both, &[OrgId], 8));
            assert!(!outside(&both, &[OrgId], 7));
        }

        let titling_elsewhere = building(|b| {
            b.can(Action::Update, post::Entity).when(|p| p.eq(OrgId, 7));
            b.can(Action::Update, post::Entity)
                .when(|p| p.eq(OrgId, 8))
                .fields([OrgId]);
            b.cannot(Action::Update, post::Entity)
                .when(|p| p.eq(OrgId, 9));
        });
        assert!(!outside(&titling_elsewhere, &[OrgId], 8));
        assert!(outside(&titling_elsewhere, &[OrgId, Title], 8));
        assert!(!outside(&titling_elsewhere, &[OrgId, Title], 7));
        let hook_moves_it = outside(&titling_elsewhere, &[], 10);
        assert!(hook_moves_it, "its caller chose no column");
    }

    mod renamed {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "renamed")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            #[sea_orm(column_name = "display_title")]
            pub headline: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    #[test]
    fn a_grant_names_a_column_by_identity_and_a_refusal_as_the_table_does() {
        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, renamed::Entity)
            .fields([renamed::Column::Headline]);
        let ability = b.build().unwrap();
        assert!(
            ability
                .condition_for_columns::<renamed::Entity>(
                    Action::Update,
                    &[renamed::Column::Headline],
                )
                .is_ok()
        );

        let mut b = crate::AbilityBuilder::new();
        b.can(Action::Update, renamed::Entity)
            .fields([renamed::Column::Id]);
        let refused = b
            .build()
            .unwrap()
            .condition_for_columns::<renamed::Entity>(Action::Update, &[renamed::Column::Headline])
            .unwrap_err();
        assert_eq!(refused.columns, ["display_title"]);
    }

    /// The `WHERE` the row an update writes is held to, and the columns the rules read of it,
    /// its caller having set every column of `set`; `None` when it is held to nothing.
    fn written(ability: &Ability, set: &[post::Column]) -> Option<(String, Vec<&'static str>)> {
        let written = written_row::<post::Entity>(ability, set)?;
        Some((where_of(written.condition), written.read))
    }

    const ORG_SEVEN: &str = r#""posts"."org_id" = 7"#;

    /// Read of `old` under the table's name, which alone would read the row written.
    const STARTED_DRAFT: &str = r#"EXISTS(SELECT 1 FROM (SELECT "old"."id", "old"."org_id", "old"."title", "old"."parent_id") AS "posts" WHERE "posts"."title" = 'draft')"#;

    /// In the entity's order, whatever the order a rule reads them in or the update sets them.
    #[test]
    fn a_refusal_names_the_columns_a_rule_reads_that_its_caller_set() {
        let ability = building(|b| {
            b.can(Action::Update, post::Entity).when(|p| {
                p.all([
                    p.eq(post::Column::Title, "draft"),
                    p.eq(post::Column::OrgId, 7),
                ])
            });
            b.can(Action::Delete, post::Entity)
                .when(|p| p.eq(post::Column::Id, 1));
        });
        let named = |set: &[post::Column]| {
            let written = written_row::<post::Entity>(&ability, set).unwrap();
            assert_eq!(written.read, ["org_id", "title"]);
            written.refused
        };

        use post::Column::{Id, OrgId, ParentId, Title};
        assert_eq!(named(&[ParentId, Title, OrgId]), ["org_id", "title"]);
        assert_eq!(named(&[ParentId, Title]), ["title"]);
        assert!(named(&[ParentId, Id]).is_empty());
    }

    #[test]
    fn an_update_no_when_narrows_holds_no_row_it_writes() {
        let ability = building(|b| {
            b.can(Action::Update, post::Entity).from(titled("draft"));
            b.can(Action::Delete, post::Entity).when(in_org_id(7));
        });
        assert_eq!(written(&ability, &[post::Column::Title]), None);
    }

    #[test]
    fn a_denial_bars_the_row_an_update_writes() {
        let ability = building(|b| {
            b.can(Action::Update, post::Entity);
            b.cannot(Action::Update, post::Entity)
                .when(titled("sealed"));
        });
        let (held, columns) = written(&ability, &[post::Column::Title]).unwrap();
        assert!(held.contains(r#"NOT "posts"."title" = 'sealed'"#), "{held}");
        assert_eq!(columns, ["title"]);
    }

    /// A row found under the grant permitting a column is held to that one, never to another
    /// grant's rows.
    #[test]
    fn a_row_written_is_held_to_the_grants_permitting_what_its_caller_chose() {
        let ability = building(|b| {
            b.can(Action::Update, post::Entity)
                .when(in_org_id(7))
                .fields([post::Column::OrgId]);
            b.can(Action::Update, post::Entity)
                .when(in_org_id(8))
                .fields([post::Column::Title]);
        });
        let chosen = [post::Column::OrgId];
        let held = written_row::<post::Entity>(&ability, &chosen).unwrap();
        assert_eq!(where_of(held.condition), ORG_SEVEN);
    }

    fn titled(
        title: &'static str,
    ) -> impl FnOnce(PredicateBuilder<post::Entity>) -> Predicate<post::Entity> {
        move |p| p.eq(post::Column::Title, title)
    }

    /// Org 7's posts, updated from their draft.
    fn drafts_of_org_seven(b: &mut crate::AbilityBuilder) {
        b.can(Action::Update, post::Entity)
            .when(in_org_id(7))
            .from(titled("draft"));
    }

    #[test]
    fn a_rules_from_is_asked_of_the_row_an_update_starts_from_alone() {
        let ability = building(drafts_of_org_seven);
        let draft = post::Model {
            title: "draft".into(),
            ..a_post()
        };

        let standing = sql(&ability, Action::Update);
        assert!(
            standing.contains(ORG_SEVEN) && standing.contains(r#""posts"."title" = 'draft'"#),
            "{standing}",
        );
        let found = found_row::<post::Entity>(&ability, Action::Update, &[post::Column::Title]);
        let found = where_of(found.expect("no column is withheld"));
        assert!(standing.ends_with(&format!(" WHERE {found}")), "{found}");
        assert!(ability.can::<post::Entity>(Action::Update, &draft));
        assert!(!ability.can::<post::Entity>(Action::Update, &a_post()));
        assert_eq!(
            written(&ability, &[post::Column::Title]),
            Some((format!("{ORG_SEVEN} AND {STARTED_DRAFT}"), vec!["org_id"])),
        );
    }

    /// The denial was decided where the update started: `NOT (1 = 0)` bars no row written.
    #[test]
    fn a_denial_saying_from_bars_no_row_written() {
        let ability = building(|b| {
            drafts_of_org_seven(b);
            b.cannot(Action::Update, post::Entity)
                .from(titled("locked"));
        });

        assert_eq!(
            written(&ability, &[post::Column::OrgId]),
            Some((
                format!("{ORG_SEVEN} AND {STARTED_DRAFT} AND (NOT (1 = 0))"),
                vec!["org_id"]
            )),
        );
        let locked = post::Model {
            title: "locked".into(),
            ..a_post()
        };
        assert!(!ability.can::<post::Entity>(Action::Update, &locked));
    }

    #[test]
    fn an_intersection_holds_a_row_written_to_both_sides_and_its_start_to_their_from() {
        let unparented = building(|b| {
            b.can(Action::Update, post::Entity)
                .when(|p| p.is_null(post::Column::ParentId));
        });
        let ability = building(drafts_of_org_seven).narrowed_to(&unparented);

        let (held, _) = written(&ability, &[post::Column::OrgId]).unwrap();
        assert!(
            held.contains(ORG_SEVEN)
                && held.contains(r#""posts"."parent_id" IS NULL"#)
                && held.contains(STARTED_DRAFT),
            "{held}",
        );
    }
}
