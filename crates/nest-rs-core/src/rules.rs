//! Which values are held to rules, an edge's argument and what a field of an input or of a config
//! holds, and how each is reached. A type
//! implementing `validator::Validate` is validated by it ([`Declared`]); an
//! `Option`, a `Result`, a list, a map, a pointer and a tuple answer for the
//! values they hold ([`Through`]), one inside another to any depth, since
//! `validator` validates no `Option`, no `Result`, no owned map, no pointer and
//! no tuple and so reaches none of them inside a list
//! (`.claude/upstream/validator.md`). `Reach` keeps the impls apart and a type
//! has one reach or none: a shape its owner validates when its value is
//! `Validate` (a list or a slice, by `validator`) answers here only over a
//! value itself reached [`Through`] a shape; one nothing validates (an
//! `Option`, a `Result`, a map, a pointer, a tuple) answers over any. A second
//! reach for one type is E0283 at every use, so a shape joins only where no
//! developer's crate can implement `Validate` for it, which the orphan rule
//! decides. A `Box` alone joins all the same: one written for a `Box` of an
//! app's own type, itself `Validate`, does not compile, where leaving it out
//! would run no rule and say nothing.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, LinkedList, VecDeque};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use uuid::Uuid;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

/// The key `validator` files a list's failures under when the list is validated
/// as a value, an argument or an item of another list, where no field names it
/// (`.claude/upstream/validator.md`), and the key the walks here file theirs under.
pub const UNNAMED_LIST: &str = "_tmp_validator";

/// A value held to rules, `Reach` saying where they are declared.
pub trait Rules<Reach> {
    /// Run the rules the value, or each value it holds, declares.
    fn check(&self) -> Result<(), ValidationErrors>;
}

/// The reach of a type declaring its rules itself: `validator` validates it.
pub struct Declared(());

/// The reach of a shape answering for the value it holds, itself reached by `Reach`.
pub struct Through<Reach>(PhantomData<Reach>);

impl<T: Validate + ?Sized> Rules<Declared> for T {
    fn check(&self) -> Result<(), ValidationErrors> {
        T::validate(self)
    }
}

impl<T, Reach> Rules<Through<Reach>> for Option<T>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        match self {
            Some(value) => <T as Rules<Reach>>::check(value),
            None => Ok(()),
        }
    }
}

impl<T, E, Reach> Rules<Through<Reach>> for Result<T, E>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        match self {
            Ok(value) => <T as Rules<Reach>>::check(value),
            Err(_) => Ok(()),
        }
    }
}

// A key is held to nothing, as `validator` holds a map's (`.claude/upstream/validator.md`):
// a reach over `K` beside this one gives a map of ruled keys and ruled values two, E0283.
impl<K, V, S, Reach> Rules<Through<Reach>> for HashMap<K, V, S>
where
    V: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        check_each::<V, Reach>(self.values())
    }
}

impl<K, V, Reach> Rules<Through<Reach>> for BTreeMap<K, V>
where
    V: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        check_each::<V, Reach>(self.values())
    }
}

/// A pointer answers for the value it points to, a slice among them, and adds
/// no level to what a refusal says.
macro_rules! pointers {
    ($($pointer:ident),* $(,)?) => {
        $(
            impl<T: ?Sized, Reach> Rules<Through<Reach>> for $pointer<T>
            where
                T: Rules<Reach>,
            {
                fn check(&self) -> Result<(), ValidationErrors> {
                    <T as Rules<Reach>>::check(self)
                }
            }
        )*
    };
}

pointers!(Arc, Box, Rc);

impl<T: ?Sized + ToOwned, Reach> Rules<Through<Reach>> for Cow<'_, T>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        <T as Rules<Reach>>::check(self)
    }
}

/// The lists `validator` validates when their item is `Validate`, a slice among
/// them: each answers here over an item reached through a shape, which
/// `validator` does not validate.
macro_rules! lists {
    ($($list:ty),* $(,)?) => {
        $(
            impl<T, Reach> Rules<Through<Through<Reach>>> for $list
            where
                T: Rules<Through<Reach>>,
            {
                fn check(&self) -> Result<(), ValidationErrors> {
                    check_each::<T, Through<Reach>>(self.iter())
                }
            }
        )*
    };
}

lists!(
    Vec<T>,
    VecDeque<T>,
    LinkedList<T>,
    HashSet<T>,
    BTreeSet<T>,
    BinaryHeap<T>,
    [T]
);

impl<T, Reach, const N: usize> Rules<Through<Through<Reach>>> for [T; N]
where
    T: Rules<Through<Reach>>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        check_each::<T, Through<Reach>>(self.iter())
    }
}

/// A tuple's element: held to rules by `Reach` ([`Held`]), or a scalar, which
/// holds no value that could declare any ([`Scalar`]).
pub trait Element<Reach> {
    /// File the element's failure, when it has one, under its position.
    fn file(&self, position: usize, failing: &mut Failing);
}

/// The reach of a tuple's element held to rules by `Reach`.
pub struct Held<Reach>(PhantomData<Reach>);

/// The reach of a tuple's element that is a scalar.
pub struct Scalar(());

impl<T, Reach> Element<Held<Reach>> for T
where
    T: Rules<Reach>,
{
    fn file(&self, position: usize, failing: &mut Failing) {
        if let Err(errors) = <T as Rules<Reach>>::check(self) {
            failing.insert(position, Box::new(errors));
        }
    }
}

macro_rules! scalars {
    ($($scalar:ty),* $(,)?) => {
        $(
            impl Element<Scalar> for $scalar {
                fn file(&self, _: usize, _: &mut Failing) {}
            }
        )*
    };
}

scalars!(
    bool, char, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64, String,
    Uuid,
);

macro_rules! scalar {
    ($element:ident) => {
        Scalar
    };
}

/// A tuple answers for its elements. No bound says "this type is held to no
/// rule", so each element says which it is, held or a scalar, and there is one
/// impl per position the first held element takes: a scalar before it, held or
/// a scalar after it. A tuple with no held element has no reach.
macro_rules! tuples {
    (@from [$($before:ident)*]) => {};
    (@from [$($before:ident)*] $first:ident $first_reach:ident $first_position:tt $($after:ident $after_reach:ident $after_position:tt)*) => {
        impl<$($before,)* $first, $first_reach, $($after, $after_reach,)*>
            Rules<Through<($(scalar!($before),)* Held<$first_reach>, $($after_reach,)*)>>
            for ($($before,)* $first, $($after,)*)
        where
            $($before: Element<Scalar>,)*
            $first: Rules<$first_reach>,
            $($after: Element<$after_reach>,)*
        {
            fn check(&self) -> Result<(), ValidationErrors> {
                let mut failing = Failing::new();
                <$first as Element<Held<$first_reach>>>::file(&self.$first_position, $first_position, &mut failing);
                $(<$after as Element<$after_reach>>::file(&self.$after_position, $after_position, &mut failing);)*
                listed(failing)
            }
        }
        tuples!(@from [$($before)* $first] $($after $after_reach $after_position)*);
    };
    ($([$($element:ident $reach:ident $position:tt)+])+) => {
        $(tuples!(@from [] $($element $reach $position)+);)+
    };
}

tuples! {
    [A RA 0]
    [A RA 0 B RB 1]
    [A RA 0 B RB 1 C RC 2]
    [A RA 0 B RB 1 C RC 2 D RD 3]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9 K RK 10]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9 K RK 10 L RL 11]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9 K RK 10 L RL 11 M RM 12]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9 K RK 10 L RL 11 M RM 12 N RN 13]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9 K RK 10 L RL 11 M RM 12 N RN 13 O RO 14]
    [A RA 0 B RB 1 C RC 2 D RD 3 E RE 4 F RF 5 G RG 6 H RH 7 I RI 8 J RJ 9 K RK 10 L RL 11 M RM 12 N RN 13 O RO 14 P RP 15]
}

/// A walk's failing items, each under its position.
pub(crate) type Failing = BTreeMap<usize, Box<ValidationErrors>>;

/// Each failing item under its position, counted as `validator` counts a
/// list's and filed under the key it files one, so one reading serves both.
pub fn check_each<'a, T, Reach>(items: impl Iterator<Item = &'a T>) -> Result<(), ValidationErrors>
where
    T: Rules<Reach> + 'a,
{
    listed(
        items
            .enumerate()
            .filter_map(|(position, item)| {
                <T as Rules<Reach>>::check(item)
                    .err()
                    .map(|errors| (position, Box::new(errors)))
            })
            .collect(),
    )
}

/// The failing items filed under the key `validator` files a list's, so one
/// reading serves a list, a map and a tuple.
fn listed(failing: Failing) -> Result<(), ValidationErrors> {
    if failing.is_empty() {
        return Ok(());
    }
    let mut errors = ValidationErrors::new();
    errors.errors_mut().insert(
        Cow::Borrowed(UNNAMED_LIST),
        ValidationErrorsKind::List(failing),
    );
    Err(errors)
}

/// No context: what a decorator gives `validator`'s derive, which then writes `ValidateArgs`
/// alone and leaves `Validate` to it.
pub struct NoContext;

/// What a field holds, for [`HeldRun`] to be picked over [`NothingHeld`] where its type is
/// reached: `(&HeldRules(&self.address)).run()`.
pub struct HeldRules<'a, T: ?Sized>(pub &'a T);

impl<T: ?Sized> Clone for HeldRules<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: ?Sized> Copy for HeldRules<'_, T> {}

/// First choice: what the field holds declares rules, which run.
pub trait HeldRun<Reach> {
    /// Run them.
    fn run(&self) -> Result<(), ValidationErrors>;
}

impl<T: Rules<Reach> + ?Sized, Reach> HeldRun<Reach> for HeldRules<'_, T> {
    fn run(&self) -> Result<(), ValidationErrors> {
        <T as Rules<Reach>>::check(self.0)
    }
}

/// Last choice: it declares none.
pub trait NothingHeld: Sized {
    /// Accept it.
    fn run(self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

impl<T: ?Sized> NothingHeld for HeldRules<'_, T> {}

/// File under `field` what `held` refuses, unless a rule of the field's own did: what a list too
/// long holds is not looked at.
pub fn beneath(
    errors: &mut ValidationErrors,
    field: &'static str,
    held: impl FnOnce() -> Result<(), ValidationErrors>,
) {
    if !errors.errors().contains_key(field) {
        errors.merge_self(field, held());
    }
}

#[cfg(test)]
#[expect(
    clippy::needless_borrow,
    reason = "each probe is called as an expansion calls it, whichever choice resolves"
)]
mod tests {
    use std::borrow::Cow;
    use std::collections::{
        BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, LinkedList, VecDeque,
    };
    use std::rc::Rc;
    use std::sync::Arc;

    use serde_json::{Value, json};
    use uuid::Uuid;
    use validator::{Validate, ValidationErrors, ValidationErrorsKind};

    use super::{HeldRules, HeldRun as _, NothingHeld as _, UNNAMED_LIST};

    #[derive(Validate, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
    struct Guarded {
        #[validate(length(min = 1))]
        name: String,
    }

    fn guarded(name: &str) -> Guarded {
        Guarded {
            name: name.to_owned(),
        }
    }

    /// Each failure's code, under its field and its position, as a refusal nests them.
    fn said(errors: &ValidationErrors) -> Option<Value> {
        let listed = |items: &BTreeMap<usize, Box<ValidationErrors>>| {
            let items = items.iter().map(|(at, held)| (at.to_string(), said(held)));
            items.collect::<BTreeMap<_, _>>()
        };
        if let Some(ValidationErrorsKind::List(items)) = errors.errors().get(UNNAMED_LIST) {
            return Some(json!(listed(items)));
        }
        let fields = errors.errors().iter().map(|(field, kind)| {
            let said = match kind {
                ValidationErrorsKind::Field(failed) => {
                    let codes = failed.iter().map(|failed| json!({ "code": failed.code }));
                    codes.collect::<Value>()
                }
                ValidationErrorsKind::Struct(held) => json!(said(held)),
                ValidationErrorsKind::List(items) => json!(listed(items)),
            };
            (field.to_string(), said)
        });
        Some(json!(fields.collect::<BTreeMap<_, _>>()))
    }

    fn length() -> Value {
        json!({ "name": [{ "code": "length" }] })
    }

    #[test]
    fn an_option_inside_a_list_is_held_at_the_position_the_client_sent() {
        let listed = vec![Some(guarded("x")), None, Some(guarded(""))];
        let Err(err) = (&HeldRules(&listed)).run() else {
            panic!("the third item must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "2": length() })));
    }

    #[test]
    fn a_map_inside_a_list_is_held_value_by_value_and_its_key_is_never_said() {
        let listed = vec![
            BTreeMap::new(),
            BTreeMap::from([("draft".to_owned(), guarded(""))]),
        ];
        let Err(err) = (&HeldRules(&listed)).run() else {
            panic!("the value under `draft` must fail the length rule");
        };
        let details = said(&err).expect("the failing value's fields");
        assert_eq!(details, json!({ "1": { "0": length() } }));
        assert!(!details.to_string().contains("draft"), "{details}");
    }

    #[test]
    fn a_map_and_an_option_inside_a_map_are_held() {
        let nested: BTreeMap<String, BTreeMap<String, Guarded>> = BTreeMap::from([(
            "outer".to_owned(),
            BTreeMap::from([("inner".to_owned(), guarded(""))]),
        )]);
        let Err(err) = (&HeldRules(&nested)).run() else {
            panic!("the inner value must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": { "0": length() } })));

        let optional = HashMap::from([("draft".to_owned(), Some(guarded("")))]);
        let Err(err) = (&HeldRules(&optional)).run() else {
            panic!("the value under `draft` must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": length() })));

        let absent = HashMap::from([("draft".to_owned(), None::<Guarded>)]);
        assert!((&HeldRules(&absent)).run().is_ok());
    }

    #[derive(Validate)]
    struct Ledger {
        #[validate(nested)]
        entries: BTreeMap<Guarded, Guarded>,
    }

    #[test]
    fn a_map_is_held_to_its_values_rules_alone_whatever_its_key_declares() {
        let both = BTreeMap::from([(guarded(""), guarded(""))]);
        let Err(err) = (&HeldRules(&both)).run() else {
            panic!("the value must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": length() })));

        let key_alone = HashMap::from([(guarded(""), guarded("x"))]);
        assert!((&HeldRules(&key_alone)).run().is_ok());
        let unruled = BTreeMap::from([(guarded(""), 0_u8)]);
        assert!((&HeldRules(&unruled)).run().is_ok());
    }

    /// `.claude/upstream/validator.md`: the day this fails, `validator` validates a key
    /// and the map's reach is decided again.
    #[test]
    fn upstream_validator_still_holds_a_map_to_its_values_rules_alone() {
        let ledger = Ledger {
            entries: BTreeMap::from([(guarded(""), guarded("x"))]),
        };
        assert!(ledger.validate().is_ok());
    }

    #[test]
    fn a_list_inside_a_map_or_an_option_keeps_each_position() {
        let keyed = BTreeMap::from([("draft".to_owned(), vec![guarded("x"), guarded("")])]);
        let Err(err) = (&HeldRules(&keyed)).run() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": { "1": length() } })));

        let optional = Some(vec![Some(guarded(""))]);
        let Err(err) = (&HeldRules(&optional)).run() else {
            panic!("the first item must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": length() })));

        let twice = Some(Some(guarded("")));
        let Err(err) = (&HeldRules(&twice)).run() else {
            panic!("the value must fail the length rule");
        };
        assert_eq!(said(&err), Some(length()));
    }

    #[test]
    fn a_result_is_held_to_the_rules_of_the_value_its_ok_holds_and_its_err_to_none() {
        let held = Ok::<Guarded, Guarded>(guarded(""));
        let Err(err) = (&HeldRules(&held)).run() else {
            panic!("the value its `Ok` holds must fail the length rule");
        };
        assert_eq!(said(&err), Some(length()));

        let unheld = Err::<Guarded, Guarded>(guarded(""));
        assert!((&HeldRules(&unheld)).run().is_ok());
        let kept = Ok::<Guarded, Guarded>(guarded("x"));
        assert!((&HeldRules(&kept)).run().is_ok());
        let unruled = Ok::<u8, Guarded>(3);
        assert!((&HeldRules(&unruled)).run().is_ok());

        let listed = vec![
            Ok::<Option<Guarded>, ()>(Some(guarded("x"))),
            Ok(Some(guarded(""))),
        ];
        let Err(err) = (&HeldRules(&listed)).run() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "1": length() })));
    }

    #[test]
    fn every_list_validator_names_answers_for_an_item_it_does_not_validate() {
        let expected = json!({ "0": length() });
        let deque = VecDeque::from([Some(guarded(""))]);
        let linked = LinkedList::from([Some(guarded(""))]);
        let hashed = HashSet::from([Some(guarded(""))]);
        let ordered = BTreeSet::from([Some(guarded(""))]);
        let heap = BinaryHeap::from([Some(guarded(""))]);
        let array = [Some(guarded(""))];
        for (list, refused) in [
            ("VecDeque", (&HeldRules(&deque)).run()),
            ("LinkedList", (&HeldRules(&linked)).run()),
            ("HashSet", (&HeldRules(&hashed)).run()),
            ("BTreeSet", (&HeldRules(&ordered)).run()),
            ("BinaryHeap", (&HeldRules(&heap)).run()),
            ("array", (&HeldRules(&array)).run()),
        ] {
            let Err(err) = refused else {
                panic!("the {list}'s item must fail the length rule");
            };
            assert_eq!(said(&err).as_ref(), Some(&expected), "{list}");
        }
    }

    #[test]
    fn a_shape_holding_no_rules_is_a_no_op() {
        let listed = vec![Some(String::new())];
        assert!((&HeldRules(&listed)).run().is_ok());
        let keyed = HashMap::from([(
            "k".to_owned(),
            vec![BTreeMap::from([("k".to_owned(), 0_u8)])],
        )]);
        assert!((&HeldRules(&keyed)).run().is_ok());
        let twice = Some(Some(3_u8));
        assert!((&HeldRules(&twice)).run().is_ok());
    }

    enum Ruled {
        One(Guarded),
    }

    impl Validate for Ruled {
        fn validate(&self) -> Result<(), ValidationErrors> {
            match self {
                Self::One(payload) => payload.validate(),
            }
        }
    }

    enum Unruled {
        One(Guarded),
    }

    #[test]
    fn a_tagged_union_is_held_to_the_rules_it_declares_itself_and_to_none_it_does_not() {
        let declared = Ruled::One(guarded(""));
        let Err(err) = (&HeldRules(&declared)).run() else {
            panic!("the payload must fail the length rule");
        };
        assert_eq!(said(&err), Some(length()));

        let undeclared = Unruled::One(guarded(""));
        assert!((&HeldRules(&undeclared)).run().is_ok());
        let Unruled::One(payload) = undeclared;
        assert!(
            payload.validate().is_err(),
            "the payload breaks rules no edge ran"
        );
    }

    #[test]
    fn a_pointer_is_held_to_the_rules_of_the_value_it_points_to() {
        let shared = Arc::new(guarded(""));
        let Err(err) = (&HeldRules(&shared)).run() else {
            panic!("the value the `Arc` points to must fail the length rule");
        };
        assert_eq!(said(&err), Some(length()));

        let counted = Rc::new(guarded(""));
        assert!((&HeldRules(&counted)).run().is_err(), "Rc");
        let owned = Cow::<Guarded>::Owned(guarded(""));
        assert!((&HeldRules(&owned)).run().is_err(), "Cow");

        let kept = Arc::new(guarded("x"));
        assert!((&HeldRules(&kept)).run().is_ok());
        let unruled = Arc::new(String::new());
        assert!((&HeldRules(&unruled)).run().is_ok());

        let optional = Arc::new(Some(guarded("")));
        let Err(err) = (&HeldRules(&optional)).run() else {
            panic!("the value the `Option` holds must fail the length rule");
        };
        assert_eq!(said(&err), Some(length()));

        let listed = vec![Arc::new(guarded("x")), Arc::new(guarded(""))];
        let Err(err) = (&HeldRules(&listed)).run() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "1": length() })));
    }

    #[test]
    fn a_slice_behind_a_pointer_is_held_item_by_item() {
        let items = || vec![guarded("x"), guarded("")];
        let expected = json!({ "1": length() });
        let boxed: Box<[Guarded]> = items().into_boxed_slice();
        let shared: Arc<[Guarded]> = Arc::from(items());
        let counted: Rc<[Guarded]> = Rc::from(items());
        let owned: Cow<'_, [Guarded]> = Cow::Owned(items());
        for (pointer, refused) in [
            ("Box", (&HeldRules(&boxed)).run()),
            ("Arc", (&HeldRules(&shared)).run()),
            ("Rc", (&HeldRules(&counted)).run()),
            ("Cow", (&HeldRules(&owned)).run()),
        ] {
            let Err(err) = refused else {
                panic!("the {pointer}'s second item must fail the length rule");
            };
            assert_eq!(said(&err).as_ref(), Some(&expected), "{pointer}");
        }

        let optional: Box<[Option<Guarded>]> = vec![None, Some(guarded(""))].into_boxed_slice();
        let Err(err) = (&HeldRules(&optional)).run() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(said(&err), Some(expected));

        let unruled: Box<[String]> = vec![String::new()].into_boxed_slice();
        assert!((&HeldRules(&unruled)).run().is_ok());
    }

    /// As a type that holds itself does.
    #[test]
    fn a_box_is_held_to_the_rules_of_the_value_it_holds() {
        let boxed = Box::new(guarded(""));
        let array = Box::new([guarded("x"), guarded("")]);
        let tuple = Box::new((0_u8, guarded("")));
        let optional = Some(Box::new(guarded("")));
        let listed = vec![Box::new(Some(guarded("")))];
        for (shape, refused, expected) in [
            ("Box", (&HeldRules(&boxed)).run(), length()),
            (
                "Box of an array",
                (&HeldRules(&array)).run(),
                json!({ "1": length() }),
            ),
            (
                "Box of a tuple",
                (&HeldRules(&tuple)).run(),
                json!({ "1": length() }),
            ),
            ("Option of a Box", (&HeldRules(&optional)).run(), length()),
            (
                "list of a Box",
                (&HeldRules(&listed)).run(),
                json!({ "0": length() }),
            ),
        ] {
            let Err(err) = refused else {
                panic!("{shape}: the value must fail the length rule");
            };
            assert_eq!(said(&err), Some(expected), "{shape}");
        }
        assert!((&HeldRules(&Box::new(0_u8))).run().is_ok());
    }

    #[test]
    fn a_tuple_is_held_to_the_rules_of_each_element_under_its_position() {
        let both = (guarded(""), guarded(""));
        let Err(err) = (&HeldRules(&both)).run() else {
            panic!("both elements must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": length(), "1": length() })));

        let second = (guarded("x"), guarded(""));
        let Err(err) = (&HeldRules(&second)).run() else {
            panic!("the second element must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "1": length() })));

        let single = (guarded(""),);
        let Err(err) = (&HeldRules(&single)).run() else {
            panic!("the element must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": length() })));

        let kept = (guarded("x"), guarded("x"));
        assert!((&HeldRules(&kept)).run().is_ok());
    }

    #[test]
    fn a_tuple_holds_a_scalar_beside_a_held_element_and_never_says_it() {
        let paired = ("draft".to_owned(), guarded(""));
        let Err(err) = (&HeldRules(&paired)).run() else {
            panic!("the second element must fail the length rule");
        };
        let details = said(&err).expect("the failing element's fields");
        assert_eq!(details, json!({ "1": length() }));
        assert!(!details.to_string().contains("draft"), "{details}");

        let scalars = (guarded(""), 7_u64, true, 'x', 1.5_f64, Uuid::nil());
        let Err(err) = (&HeldRules(&scalars)).run() else {
            panic!("the first element must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": length() })));

        let between = (0_u8, guarded(""), String::new());
        let Err(err) = (&HeldRules(&between)).run() else {
            panic!("the second element must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "1": length() })));

        let kept = ("draft".to_owned(), guarded("x"));
        assert!((&HeldRules(&kept)).run().is_ok());
    }

    #[test]
    fn a_tuple_inside_a_shape_and_a_shape_inside_a_tuple_keep_each_position() {
        let pairs = vec![
            ("a".to_owned(), guarded("x")),
            ("b".to_owned(), guarded("")),
        ];
        let Err(err) = (&HeldRules(&pairs)).run() else {
            panic!("the second pair's value must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "1": { "1": length() } })));

        let shapes = (vec![guarded("x"), guarded("")], Some(guarded("")));
        let Err(err) = (&HeldRules(&shapes)).run() else {
            panic!("the list's second item and the option's value must fail");
        };
        assert_eq!(
            said(&err),
            Some(json!({ "0": { "1": length() }, "1": length() }))
        );

        let nested = (("k".to_owned(), guarded("")), 0_u8);
        let Err(err) = (&HeldRules(&nested)).run() else {
            panic!("the inner pair's value must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "0": { "1": length() } })));

        let optional = Some((0_u8, guarded("")));
        let Err(err) = (&HeldRules(&optional)).run() else {
            panic!("the pair's value must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "1": length() })));
    }

    #[test]
    fn a_tuple_holding_no_rules_or_an_element_it_cannot_place_is_a_no_op() {
        let scalars = ("draft".to_owned(), 7_u64);
        assert!((&HeldRules(&scalars)).run().is_ok());
        let listed = vec![("a".to_owned(), 0_u8)];
        assert!((&HeldRules(&listed)).run().is_ok());
        let unplaced = (None::<String>, guarded(""));
        assert!((&HeldRules(&unplaced)).run().is_ok());

        let placed = (Unruled::One(guarded("x")), guarded(""));
        assert!((&HeldRules(&placed)).run().is_ok());
        assert!(
            placed.1.validate().is_err(),
            "the element breaks rules no edge ran"
        );
    }

    #[test]
    fn a_sixteen_element_tuple_is_held_at_its_last_position() {
        let widest = (
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            0_u8,
            guarded(""),
        );
        let Err(err) = (&HeldRules(&widest)).run() else {
            panic!("the last element must fail the length rule");
        };
        assert_eq!(said(&err), Some(json!({ "15": length() })));
    }

    #[test]
    fn a_shape_whose_values_keep_their_rules_passes() {
        let listed = vec![Some(guarded("x"))];
        assert!((&HeldRules(&listed)).run().is_ok());
        let nested = BTreeMap::from([(
            "outer".to_owned(),
            BTreeMap::from([("inner".to_owned(), guarded("x"))]),
        )]);
        assert!((&HeldRules(&nested)).run().is_ok());
    }
}
