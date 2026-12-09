# A keyed upsert and a scoped bulk patch

Settled on 2026-12-09, from PR #30 (a contributor's `Repo::upsert_unscoped`,
`Repo::update_many`, `update_many_unscoped` and `RepoError::Rejected`), taken
in part and reworked over seven review rounds.

## Why

A projection a redelivered message or a re-imported file writes again had no
statement of its own: `insert_unscoped_or_existing` answers the row a key
already holds and writes nothing, and a read-then-write races a concurrent
writer. A bulk change to rows a condition matches loaded each row and saved it,
one round trip per row. Both are one statement in Postgres, and the framework
writes it, under the scope and the stamps every other write keeps.

## What was decided

- **`upsert_unscoped` overwrites what its caller chose, never what the insert
  path invented**, by correctness: the `SET` list is read off the row before a
  column default or `before_save` fills it, so a re-import leaving `status`
  unset does not write its default back, and a hook's insert stamp does not
  reset `created_at`. The key, the primary key, the soft-delete stamp and
  `created_at` are never overwritten; `updated_at` always is.
- **It answers `Upsertion { New, Updated }`, and `after_save` is told which**,
  by honest APIs: PostgreSQL 18's `RETURNING old` is null for an inserted row,
  so one statement tells the two apart.
- **No write lands on a tombstone, and none writes one through a key**: the
  upsert's `DO UPDATE` carries the live condition, and both on-conflict forms
  refuse a row carrying a non-null stamp — the next write meets its key among
  live rows alone, so a tombstone written there would never be met.
- **`update_many` is scoped**, by security: it holds the patch to the `Update`
  scope and `.fields` as `Repo::update` does, and no bulk write deletes or
  restores a row. It runs no hook, so `timestamps` registers its columns for
  `Repo` to stamp.
- **`RepoError::Rejected` is class `22`, `23502` and `23514` alone**, by
  correctness: the rest of class `23` (exclusion, restrict) depends on rows other
  than the one written, so it stays `Other`. It answers the opaque `500`, as
  `every-refusal-carries-its-class.md` decides for a failure that blames no one
  by its type; a service naming the constraint answers `422`.
- **A soft delete is a statement of its own**, no longer `Repo::update` run
  under `Delete`: each round found one more thing an update allows that a delete
  must not. `before_save` sees the row as loaded, the stamp is set after it,
  `WHERE … AND deleted_at IS NULL` leaves a tombstone as it stands — `COALESCE`
  would keep the stamp and still rewrite every other column — and a read on the
  miss tells a tombstone from a row outside the scope.

## What was refused

- **`update_many_unscoped`**, pending the owner: every ability-less write
  inserts, or meets the row holding its key, and none reaches stored rows by a
  condition. A bulk write past the ability is a new escape, a grep in the
  multi-tenant checklist and a bar its rustdoc would have to state. A job
  needing it today runs `update_many` in a job unit, which holds no ability and
  is unscoped.
- **A scoped bulk delete**: `Repo` has none, and `update_many` refuses the
  stamp, so no bulk write deletes or restores a row. A retention purge deletes
  row by row through `Repo::delete`, bounded per run.
- **`Rejected` as a `422` in `ServiceError` or `#[crud]`**: a `CHECK` names no
  input, so the framework cannot say which field the client should fix.
