//! [`DraftFile`] — a migration as it is written, but for its date.

use super::notes::note;
use super::piece::{Piece, Place, Undone};

/// How many bytes of a file's name are kept, before its date.
const NAMED: usize = 100;

/// One file of a draft.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftFile {
    /// Its name, without its date nor its extension: `add_slug`.
    pub name: String,
    /// All it holds.
    pub sql: String,
}

/// The files `pieces` make, in their order: those that share one stand together, and `name` is the
/// first's, or the first one's of them.
pub(super) fn files(pieces: &[Piece], name: &str) -> Vec<DraftFile> {
    let shared = |piece: &Piece| piece.place == Place::Shared;
    let groups: Vec<_> = pieces
        .chunk_by(|one, next| shared(one) && shared(next))
        .collect();
    let named = groups.iter().position(|group| shared(&group[0]));
    let named = named.unwrap_or_default();
    let files = groups.iter().enumerate().map(|(nth, group)| DraftFile {
        name: match nth == named {
            true => name.to_owned(),
            false => file_name(&group[0].name),
        },
        sql: written(group),
    });
    files.collect()
}

fn written(group: &[Piece]) -> String {
    let outside = match group[0].place {
        Place::Outside => "-- outside a transaction\n",
        _ => "",
    };
    let up: Vec<_> = group.iter().map(|piece| piece.up.join("\n")).collect();
    let undone = match &group[0].undone {
        Undone::Never(why) => note(&format!("cannot be undone: {why}")),
        Undone::By(_) => {
            let down = group.iter().rev().filter_map(|piece| match &piece.undone {
                Undone::By(down) => Some(down.join("\n")),
                Undone::Never(_) => None,
            });
            format!("-- down\n{}", down.collect::<Vec<_>>().join("\n\n"))
        }
    };
    format!("{outside}{}\n\n{undone}\n", up.join("\n\n"))
}

/// `wanted` as a file may be named.
fn file_name(wanted: &str) -> String {
    let kept = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let name = wanted.chars().map(|c| if kept(c) { c } else { '_' });
    name.take(NAMED).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(name: &str) -> Piece {
        let (up, down) = (format!("ADD {name};"), format!("DROP {name};"));
        Piece::shared(name.into(), vec![up], vec![down])
    }

    fn alone(name: &str) -> Piece {
        Piece::alone(
            name.into(),
            vec![format!("LOSE {name};")],
            Undone::Never(format!("{name} is gone")),
        )
    }

    #[test]
    fn what_is_quick_shares_a_file_undone_from_its_last_to_its_first() {
        let outside = Piece {
            place: Place::Outside,
            ..piece("index_c")
        };
        let pieces = [
            alone("in-review of\nx"),
            piece("a"),
            piece("b"),
            outside,
            piece("d"),
        ];
        let written: Vec<_> = files(&pieces, "add_slug")
            .into_iter()
            .map(|file| (file.name, file.sql))
            .collect();
        let expected = [
            (
                "in-review_of_x",
                "LOSE in-review of\nx;\n\n-- cannot be undone: in-review of\\nx is gone\n",
            ),
            (
                "add_slug",
                "ADD a;\n\nADD b;\n\n-- down\nDROP b;\n\nDROP a;\n",
            ),
            (
                "index_c",
                "-- outside a transaction\nADD index_c;\n\n-- down\nDROP index_c;\n",
            ),
            ("d", "ADD d;\n\n-- down\nDROP d;\n"),
        ];
        assert_eq!(
            written,
            expected.map(|(name, sql)| (name.into(), sql.into()))
        );
    }

    #[test]
    fn the_first_file_is_named_where_none_is_shared() {
        let named = files(&[alone("a"), alone("b")], "drop_all");
        assert_eq!([&named[0].name, &named[1].name], ["drop_all", "b"]);
        assert_eq!(files(&[], "nothing"), []);
        let long = file_name(&"é".repeat(120));
        assert_eq!(long, "_".repeat(100));
    }
}
