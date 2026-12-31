//! What a field's pipe is, and how it reaches the value it normalizes: the field's own, or what the
//! field holds, to any depth. `Reach` keeps the impls apart, as it does for
//! [`Rules`](crate::rules::Rules).

use crate::rules::Through;
use crate::secret::Secret;

/// A pipe a field names. An app reads and writes it as `nest_rs_pipes`' own, documented there.
pub trait FieldPipe {
    /// What the pipe normalizes: the field's type, or the type of what the field holds.
    type Value;
    /// Normalize `value` in place.
    fn normalize(value: &mut Self::Value);
}

/// A field's value `P` normalizes, `Reach` saying where in it.
#[diagnostic::on_unimplemented(
    message = "the pipe `{P}` does not normalize a `{Self}`",
    label = "this pipe does not take what the field holds",
    note = "a field's pipe implements `nest_rs::pipes::FieldPipe`, its `Value` the type of the field or of what the field holds",
    note = "one that refuses a value or changes its type is an argument's, bound by `Piped`: on a field, write a rule, or give the field the type it parses into"
)]
pub trait Normalized<Reach, P> {
    /// Run `P` on each value reached.
    fn normalized(&mut self);
}

/// The reach of the value a pipe takes as it is.
pub struct Itself(());

#[diagnostic::do_not_recommend]
impl<T, P: FieldPipe<Value = T>> Normalized<Itself, P> for T {
    fn normalized(&mut self) {
        P::normalize(self);
    }
}

#[diagnostic::do_not_recommend]
impl<T: Normalized<Reach, P>, Reach, P> Normalized<Through<Reach>, P> for Option<T> {
    fn normalized(&mut self) {
        self.iter_mut().for_each(T::normalized);
    }
}

#[diagnostic::do_not_recommend]
impl<T: Normalized<Reach, P>, Reach, P> Normalized<Through<Reach>, P> for Vec<T> {
    fn normalized(&mut self) {
        self.iter_mut().for_each(T::normalized);
    }
}

#[diagnostic::do_not_recommend]
impl<T: Normalized<Reach, P>, Reach, P> Normalized<Through<Reach>, P> for Secret<T> {
    fn normalized(&mut self) {
        T::normalized(self.expose_secret_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Trim;

    impl FieldPipe for Trim {
        type Value = String;
        fn normalize(value: &mut String) {
            *value = value.trim().to_owned();
        }
    }

    struct BlankToNone;

    impl FieldPipe for BlankToNone {
        type Value = Option<String>;
        fn normalize(value: &mut Option<String>) {
            *value = value.take().filter(|text| !text.trim().is_empty());
        }
    }

    fn trimmed<Reach, T: Normalized<Reach, Trim>>(mut value: T) -> T {
        value.normalized();
        value
    }

    fn text(value: &str) -> String {
        value.to_owned()
    }

    #[test]
    fn a_pipe_reaches_what_each_shape_holds_one_inside_another() {
        assert_eq!(trimmed(text(" a ")), "a");
        assert_eq!(trimmed(None::<String>), None);
        assert_eq!(trimmed(vec![text(" a "), text("b ")]), ["a", "b"]);
        assert_eq!(trimmed(Secret::new(text(" a "))).expose_secret(), "a");
        assert_eq!(
            trimmed(Some(vec![Some(text(" a "))])),
            Some(vec![Some(text("a"))])
        );
    }

    #[test]
    fn a_pipe_of_a_whole_shape_takes_the_shape() {
        for (held, left) in [(" ", None), (" a ", Some(text(" a ")))] {
            let mut held = Some(text(held));
            Normalized::<_, BlankToNone>::normalized(&mut held);
            assert_eq!(held, left);
        }
    }
}
