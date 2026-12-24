//! A literal reads no table, leaves no parenthesis and writes no value: each refusal says
//! what to write.

use nest_rs_orm_macros::condition;

fn main() {
    let typed = "rust";
    let _ = condition!(typed);
    let _ = condition!("id = 1", typed);
    let _ = condition!("true) OR (true");
    let _ = condition!("(true");
    let _ = condition!("name = 'it");
    let _ = condition!("true -- ");
    let _ = condition!("true # ");
    let _ = condition!("true; true");
    let _ = condition!("name = $1");
    let _ = condition!(r"name = 'a\b'");
    let _ = condition!("name = U&'a'");
    let _ = condition!("name = {typed");
    let _ = condition!("name = typed}");
    let _ = condition!("name LIKE '%{typed}%'");
    let _ = condition!("name = x{typed}");
    let _ = condition!("name = {let}");
    let _ = condition!("t1.hidden = 'h'");
    let _ = condition!("tags ? 'a'");
    let _ = condition!("id IN (SELECT id FROM post)");
    let _ = condition!("\"query_to_xml\"('x', true, false, '') IS NULL");
}
