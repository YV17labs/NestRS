# A key `#[expose]` does not read is a compile error

Settled on 2026-12-22, by correctness: a key the macro parsed and then dropped said
the entity did what it did not. Each is refused at the key, naming what to add or
drop; `nest-rs-seaorm-macros`' `attr.rs` holds the list and its tests.

**Refused:**

- **`service` without `graphql`, kept as a claim checked against `CrudService`.** The
  service's `type Entity` already states the link, so the key would be a second
  statement of one fact.
- **Documenting the keys as inert.** A rule on a column no input carries reads as a
  check that runs.
- **A warning.** A proc macro has none on stable.

**Kept, since something reads them:** `input(create)` on `deleted_at`, an insert of a
row already deleted; `input(update)` on `created_at`, which `timestamps` stamps on
insert alone; and a field's `complexity` on an entity without `graphql`, which another
build's header, under a `#[cfg_attr]`, may carry while the fields are written once.
