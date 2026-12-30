//! Covers `src/inventory.rs`: which entities a binary holds, and in which order.

use nest_rs_database::__private::linked_entities;

mod sales {
    #[expect(dead_code, reason = "what the struct declares is read, never a row")]
    #[nest_rs_orm_macros::entity(table = "sales.linked")]
    struct Linked {
        id: i64,
    }
}

mod billing {
    #[expect(dead_code, reason = "what the struct declares is read, never a row")]
    #[nest_rs_orm_macros::entity(table = "billing.linked")]
    struct Linked {
        id: i64,
    }

    #[expect(dead_code, reason = "what the struct declares is read, never a row")]
    #[nest_rs_orm_macros::entity]
    struct Attached {
        id: i64,
    }
}

#[test]
fn each_entity_of_the_binary_is_listed_by_name_then_by_where_it_stands() {
    let linked = linked_entities();
    let here = linked
        .iter()
        .filter(|entity| entity.origin.contains("::inventory::"));
    let here: Vec<_> = here.map(|entity| entity.table.to_string()).collect();
    assert_eq!(here, ["attached", "billing.linked", "sales.linked"]);
    assert!(linked.is_sorted_by_key(|entity| (entity.name, entity.origin)));
}
