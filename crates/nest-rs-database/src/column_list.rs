//! [`ColumnList`] — columns of one entity, whatever their types.

use crate::column::Column;
use crate::column_name::ColumnName;

/// Columns of `E`: one, a group whole, or a tuple of up to sixteen of them.
#[diagnostic::on_unimplemented(
    message = "`{Self}` names no columns of `{E}`",
    note = "write one, `Post::title`, or a tuple of them, `(Post::title, Post::body)`"
)]
pub trait ColumnList<E> {
    /// Say their names in `columns`.
    fn name(self, columns: &mut Vec<ColumnName>);
}

impl<E, T> ColumnList<E> for Column<E, T> {
    fn name(self, columns: &mut Vec<ColumnName>) {
        columns.push(self.name);
    }
}

macro_rules! column_lists {
    ($first:ident $($rest:ident)*) => {
        #[diagnostic::do_not_recommend]
        impl<E, $first: ColumnList<E>, $($rest: ColumnList<E>),*> ColumnList<E>
            for ($first, $($rest,)*)
        {
            #[expect(non_snake_case, reason = "each part goes by its type's own letter")]
            fn name(self, columns: &mut Vec<ColumnName>) {
                let ($first, $($rest,)*) = self;
                $first.name(columns);
                $($rest.name(columns);)*
            }
        }
        column_lists!($($rest)*);
    };
    () => {};
}

column_lists!(A B C D F G H I J K L M N O P Q);
