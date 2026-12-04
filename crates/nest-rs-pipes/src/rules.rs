//! Which values an edge holds to rules, and how it reaches them. A type
//! implementing `validator::Validate` is validated by it ([`Declared`]); an
//! `Option`, a `Result`, a list, a map and a pointer answer for the values
//! they hold ([`Through`]), one inside another to any depth, since `validator`
//! validates no `Option`, no `Result`, no owned map and no pointer and so
//! reaches none of them inside a list (`.claude/upstream/validator.md`).
//! `Reach` keeps the impls apart and a type has one reach or none: a shape its
//! owner validates when its value is `Validate` (a list or a slice, by
//! `validator`) answers here only over a value itself reached [`Through`] a
//! shape; one nothing validates (an `Option`, a `Result`, a map, a pointer)
//! answers over any. A second reach for one type is E0283 at every use, so a
//! shape joins only where no developer's crate can implement `Validate` for
//! it, which the orphan rule decides: a `Box` joins around a slice, never
//! around one value.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, LinkedList, VecDeque};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use validator::{Validate, ValidationErrors, ValidationErrorsKind};

use crate::validate::UNNAMED_LIST;

/// A value an edge holds to rules, `Reach` saying where they are declared.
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
        each::<V, Reach>(self.values())
    }
}

impl<K, V, Reach> Rules<Through<Reach>> for BTreeMap<K, V>
where
    V: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        each::<V, Reach>(self.values())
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

pointers!(Arc, Rc);

impl<T: ?Sized + ToOwned, Reach> Rules<Through<Reach>> for Cow<'_, T>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        <T as Rules<Reach>>::check(self)
    }
}

// Around a slice alone: `Box` is fundamental, so a developer's crate may implement
// `Validate` for a `Box` of its own type, and a reach here would give that type two.
impl<T, Reach> Rules<Through<Reach>> for Box<[T]>
where
    [T]: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        <[T] as Rules<Reach>>::check(self)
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
                    each::<T, Through<Reach>>(self.iter())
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
        each::<T, Through<Reach>>(self.iter())
    }
}

/// Each failing item under its position, counted as `validator` counts a
/// list's and filed under the key it files one, so one reading serves both.
fn each<'a, T, Reach>(items: impl Iterator<Item = &'a T>) -> Result<(), ValidationErrors>
where
    T: Rules<Reach> + 'a,
{
    let failing: BTreeMap<usize, Box<ValidationErrors>> = items
        .enumerate()
        .filter_map(|(position, item)| {
            <T as Rules<Reach>>::check(item)
                .err()
                .map(|errors| (position, Box::new(errors)))
        })
        .collect();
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
    use validator::Validate;

    use crate::validate::{DeclaredRules as _, NoRules as _, ValidateProbe};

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

    fn length() -> Value {
        json!({ "name": [{ "code": "length" }] })
    }

    #[test]
    fn an_option_inside_a_list_is_held_at_the_position_the_client_sent() {
        let listed = vec![Some(guarded("x")), None, Some(guarded(""))];
        let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
            panic!("the third item must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "2": length() })));
    }

    #[test]
    fn a_map_inside_a_list_is_held_value_by_value_and_its_key_is_never_said() {
        let listed = vec![
            BTreeMap::new(),
            BTreeMap::from([("draft".to_owned(), guarded(""))]),
        ];
        let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
            panic!("the value under `draft` must fail the length rule");
        };
        let details = err.details().expect("the failing value's fields");
        assert_eq!(details, &json!({ "1": { "0": length() } }));
        assert!(!details.to_string().contains("draft"), "{details}");
    }

    #[test]
    fn a_map_and_an_option_inside_a_map_are_held() {
        let nested: BTreeMap<String, BTreeMap<String, Guarded>> = BTreeMap::from([(
            "outer".to_owned(),
            BTreeMap::from([("inner".to_owned(), guarded(""))]),
        )]);
        let Err(err) = (&ValidateProbe(&nested)).maybe_validate() else {
            panic!("the inner value must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "0": { "0": length() } })));

        let optional = HashMap::from([("draft".to_owned(), Some(guarded("")))]);
        let Err(err) = (&ValidateProbe(&optional)).maybe_validate() else {
            panic!("the value under `draft` must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "0": length() })));

        let absent = HashMap::from([("draft".to_owned(), None::<Guarded>)]);
        assert!((&ValidateProbe(&absent)).maybe_validate().is_ok());
    }

    #[derive(Validate)]
    struct Ledger {
        #[validate(nested)]
        entries: BTreeMap<Guarded, Guarded>,
    }

    #[test]
    fn a_map_is_held_to_its_values_rules_alone_whatever_its_key_declares() {
        let both = BTreeMap::from([(guarded(""), guarded(""))]);
        let Err(err) = (&ValidateProbe(&both)).maybe_validate() else {
            panic!("the value must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "0": length() })));

        let key_alone = HashMap::from([(guarded(""), guarded("x"))]);
        assert!((&ValidateProbe(&key_alone)).maybe_validate().is_ok());
        let unruled = BTreeMap::from([(guarded(""), 0_u8)]);
        assert!((&ValidateProbe(&unruled)).maybe_validate().is_ok());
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
        let Err(err) = (&ValidateProbe(&keyed)).maybe_validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "0": { "1": length() } })));

        let optional = Some(vec![Some(guarded(""))]);
        let Err(err) = (&ValidateProbe(&optional)).maybe_validate() else {
            panic!("the first item must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "0": length() })));

        let twice = Some(Some(guarded("")));
        let Err(err) = (&ValidateProbe(&twice)).maybe_validate() else {
            panic!("the value must fail the length rule");
        };
        assert_eq!(err.details(), Some(&length()));
    }

    #[test]
    fn a_result_is_held_to_the_rules_of_the_value_its_ok_holds_and_its_err_to_none() {
        let held = Ok::<Guarded, Guarded>(guarded(""));
        let Err(err) = (&ValidateProbe(&held)).maybe_validate() else {
            panic!("the value its `Ok` holds must fail the length rule");
        };
        assert_eq!(err.details(), Some(&length()));

        let unheld = Err::<Guarded, Guarded>(guarded(""));
        assert!((&ValidateProbe(&unheld)).maybe_validate().is_ok());
        let kept = Ok::<Guarded, Guarded>(guarded("x"));
        assert!((&ValidateProbe(&kept)).maybe_validate().is_ok());
        let unruled = Ok::<u8, Guarded>(3);
        assert!((&ValidateProbe(&unruled)).maybe_validate().is_ok());

        let listed = vec![
            Ok::<Option<Guarded>, ()>(Some(guarded("x"))),
            Ok(Some(guarded(""))),
        ];
        let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "1": length() })));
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
            ("VecDeque", (&ValidateProbe(&deque)).maybe_validate()),
            ("LinkedList", (&ValidateProbe(&linked)).maybe_validate()),
            ("HashSet", (&ValidateProbe(&hashed)).maybe_validate()),
            ("BTreeSet", (&ValidateProbe(&ordered)).maybe_validate()),
            ("BinaryHeap", (&ValidateProbe(&heap)).maybe_validate()),
            ("array", (&ValidateProbe(&array)).maybe_validate()),
        ] {
            let Err(err) = refused else {
                panic!("the {list}'s item must fail the length rule");
            };
            assert_eq!(err.details(), Some(&expected), "{list}");
        }
    }

    #[test]
    fn a_shape_holding_no_rules_is_a_no_op() {
        let listed = vec![Some(String::new())];
        assert!((&ValidateProbe(&listed)).maybe_validate().is_ok());
        let keyed = HashMap::from([(
            "k".to_owned(),
            vec![BTreeMap::from([("k".to_owned(), 0_u8)])],
        )]);
        assert!((&ValidateProbe(&keyed)).maybe_validate().is_ok());
        let twice = Some(Some(3_u8));
        assert!((&ValidateProbe(&twice)).maybe_validate().is_ok());
    }

    enum Ruled {
        One(Guarded),
    }

    impl Validate for Ruled {
        fn validate(&self) -> Result<(), validator::ValidationErrors> {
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
        let Err(err) = (&ValidateProbe(&declared)).maybe_validate() else {
            panic!("the payload must fail the length rule");
        };
        assert_eq!(err.details(), Some(&length()));

        let undeclared = Unruled::One(guarded(""));
        assert!((&ValidateProbe(&undeclared)).maybe_validate().is_ok());
        let Unruled::One(payload) = undeclared;
        assert!(
            payload.validate().is_err(),
            "the payload breaks rules no edge ran"
        );
    }

    #[test]
    fn a_pointer_is_held_to_the_rules_of_the_value_it_points_to() {
        let shared = Arc::new(guarded(""));
        let Err(err) = (&ValidateProbe(&shared)).maybe_validate() else {
            panic!("the value the `Arc` points to must fail the length rule");
        };
        assert_eq!(err.details(), Some(&length()));

        let counted = Rc::new(guarded(""));
        assert!((&ValidateProbe(&counted)).maybe_validate().is_err(), "Rc");
        let owned = Cow::<Guarded>::Owned(guarded(""));
        assert!((&ValidateProbe(&owned)).maybe_validate().is_err(), "Cow");

        let kept = Arc::new(guarded("x"));
        assert!((&ValidateProbe(&kept)).maybe_validate().is_ok());
        let unruled = Arc::new(String::new());
        assert!((&ValidateProbe(&unruled)).maybe_validate().is_ok());

        let optional = Arc::new(Some(guarded("")));
        let Err(err) = (&ValidateProbe(&optional)).maybe_validate() else {
            panic!("the value the `Option` holds must fail the length rule");
        };
        assert_eq!(err.details(), Some(&length()));

        let listed = vec![Arc::new(guarded("x")), Arc::new(guarded(""))];
        let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(err.details(), Some(&json!({ "1": length() })));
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
            ("Box", (&ValidateProbe(&boxed)).maybe_validate()),
            ("Arc", (&ValidateProbe(&shared)).maybe_validate()),
            ("Rc", (&ValidateProbe(&counted)).maybe_validate()),
            ("Cow", (&ValidateProbe(&owned)).maybe_validate()),
        ] {
            let Err(err) = refused else {
                panic!("the {pointer}'s second item must fail the length rule");
            };
            assert_eq!(err.details(), Some(&expected), "{pointer}");
        }

        let optional: Box<[Option<Guarded>]> = vec![None, Some(guarded(""))].into_boxed_slice();
        let Err(err) = (&ValidateProbe(&optional)).maybe_validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(err.details(), Some(&expected));

        let unruled: Box<[String]> = vec![String::new()].into_boxed_slice();
        assert!((&ValidateProbe(&unruled)).maybe_validate().is_ok());
    }

    #[test]
    fn a_box_around_one_value_is_held_to_no_rule() {
        let boxed = Box::new(guarded(""));
        assert!((&ValidateProbe(&boxed)).maybe_validate().is_ok());
        assert!(
            boxed.validate().is_err(),
            "the value breaks rules no edge ran"
        );
    }

    #[test]
    fn a_shape_whose_values_keep_their_rules_passes() {
        let listed = vec![Some(guarded("x"))];
        assert!((&ValidateProbe(&listed)).maybe_validate().is_ok());
        let nested = BTreeMap::from([(
            "outer".to_owned(),
            BTreeMap::from([("inner".to_owned(), guarded("x"))]),
        )]);
        assert!((&ValidateProbe(&nested)).maybe_validate().is_ok());
    }
}
