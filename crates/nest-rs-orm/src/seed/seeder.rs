//! [`Seeder`] — a provider that writes rows; [`LinkedSeeder`], what `#[seeder]` leaves of one in the
//! binary; and the ones an app reaches, in their order.

use std::any::TypeId;

use futures_util::future::BoxFuture;
use nest_rs_core::__private::short_type_name;
use nest_rs_core::{Container, ProviderOrder, ReachableProviders, inventory, report_inert_host};
use nest_rs_database::__private::target::ORM;

/// Rows a database is filled with, for a developer, a demonstration or a test: what
/// `#[seeder]` marks, and [`seed`](crate::seed::seed) runs.
///
/// `seed` is one unit of work: what it writes is kept where it answers `Ok`, and undone where not. It
/// is run again and again, so each row says what it meets, by `.or_existing(…)` or `.or_update(…)`,
/// and never by a plain insert, which a second run finds taken. What a `#[factory]`
/// makes meets its own.
///
/// It is the system's work, for no caller: it writes by `Repo::<Post>::unscoped()`, and what asks a
/// caller's rules is refused. A service that asks them runs under those it is given,
/// `with_ability(rules, self.svc.publish(post)).await?`.
///
/// It may give a key by hand, `.set(Country::id, 40)`: as it ends, each column the database counts in a
/// table it inserted into goes on past the highest key that table holds, and never back. So rows of one
/// table whose keys are given and rows whose keys are counted go in two seeders. Left as they are:
///
/// - a sequence no column owns, and the one a column owns where another table counts by it too: the
///   keys of its owner alone are looked at;
/// - one that counts down or starts over, or whose maximum the key passes;
/// - a column no unique index begins with;
/// - what the role may not read, and a sequence it may not count by. One it may count by and not set,
///   which `GRANT USAGE, SELECT` leaves it, goes on as far as a million, and past it a line says so.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no seeder yet",
    label = "it says no row to write",
    note = "write `impl Seeder for {Self} {{ async fn seed(&self) -> Result<()> {{ … }} }}`"
)]
pub trait Seeder: Send + Sync + 'static {
    /// Write its rows, through `Repo::unscoped()` or the services it injects.
    fn seed(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Link-time entry submitted by `#[seeder]`: one on a provider the app's module tree does not reach is
/// told and does not run.
pub struct LinkedSeeder {
    origin: &'static str,
    host: &'static str,
    name: &'static str,
    host_type_id: fn() -> TypeId,
    run: fn(&Container) -> BoxFuture<'static, anyhow::Result<()>>,
}

inventory::collect!(LinkedSeeder);

impl LinkedSeeder {
    /// `S`, declared in the module `origin` as `host`, which a command calls `name`.
    pub const fn of<S: Seeder>(
        origin: &'static str,
        host: &'static str,
        name: &'static str,
    ) -> Self {
        Self {
            origin,
            host,
            name,
            host_type_id: TypeId::of::<S>,
            run: run::<S>,
        }
    }

    pub(super) fn name(&self) -> &'static str {
        self.name
    }

    /// Whether one linked in this binary is called `word`.
    pub(super) fn is_called(word: &str) -> bool {
        inventory::iter::<LinkedSeeder>().any(|seeder| seeder.name == word)
    }

    pub(super) fn run(&self, container: &Container) -> BoxFuture<'static, anyhow::Result<()>> {
        (self.run)(container)
    }
}

fn run<S: Seeder>(container: &Container) -> BoxFuture<'static, anyhow::Result<()>> {
    let seeder = container.get::<S>();
    Box::pin(async move {
        let seeder =
            seeder.ok_or_else(|| nest_rs_core::unresolved_host(&short_type_name::<S>()))?;
        seeder.seed().await
    })
}

/// The seeders of `container`'s app, those of the modules a module imports before its own, each as
/// its `providers` list them. The others linked are told, once.
pub(super) fn reached(container: &Container) -> anyhow::Result<Vec<&'static LinkedSeeder>> {
    let reachable = ReachableProviders::of(container, "#[seeder]")?;
    let (mut seeders, others): (Vec<_>, Vec<_>) = inventory::iter::<LinkedSeeder>()
        .partition(|seeder: &&LinkedSeeder| reachable.reaches((seeder.host_type_id)()));
    for other in others {
        report_inert_host!(
            target: ORM,
            what: "#[seeder]",
            origin: other.origin,
            host: (other.host_type_id)(),
            container: container,
            host = other.host,
        );
    }
    let order = container.get::<ProviderOrder>();
    // They link in an order any change of the code shuffles.
    seeders.sort_by_cached_key(|seeder| {
        order
            .as_ref()
            .map_or(0, |order| order.rank_imports_first((seeder.host_type_id)()))
    });
    Ok(seeders)
}

/// The first of `seeders`, `until` the one it names, or why they cannot run: `module` lists them.
pub(super) fn asked(
    mut seeders: Vec<&'static LinkedSeeder>,
    until: Option<&str>,
    module: &str,
) -> Result<Vec<&'static LinkedSeeder>, String> {
    if seeders.is_empty() {
        return Err(format!(
            "`{module}` lists no seeder: write `providers = [PostsSeeder]` on it"
        ));
    }
    let names: Vec<&str> = seeders.iter().map(|seeder| seeder.name).collect();
    if let Some(at) = (1..names.len()).find(|at| names[..*at].contains(&names[*at])) {
        return Err(format!(
            "two seeders are named `{}`: rename one, since the rows its factories make are found \
             again by that name",
            names[at]
        ));
    }
    if let Some(until) = until {
        // Never quoted back: it may be anything a shell was handed.
        let last = names
            .iter()
            .position(|name| *name == until)
            .ok_or_else(|| {
                format!(
                    "no seeder has that name: this binary runs {}",
                    names.join(", ")
                )
            })?;
        seeders.truncate(last + 1);
    }
    Ok(seeders)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Writes;

    impl Seeder for Writes {
        async fn seed(&self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    static ORGS: LinkedSeeder = LinkedSeeder::of::<Writes>("shop", "OrgsSeeder", "orgs");
    static USERS: LinkedSeeder = LinkedSeeder::of::<Writes>("shop", "UsersSeeder", "users");
    static POSTS: LinkedSeeder = LinkedSeeder::of::<Writes>("shop", "PostsSeeder", "posts");
    static OTHERS: LinkedSeeder = LinkedSeeder::of::<Writes>("blog", "PostsSeeder", "posts");

    fn names(
        seeders: &[&'static LinkedSeeder],
        until: Option<&str>,
    ) -> Result<Vec<&'static str>, String> {
        let asked = asked(seeders.to_vec(), until, "SeedModule")?;
        Ok(asked.iter().map(|seeder| seeder.name()).collect())
    }

    #[test]
    fn a_name_is_the_last_to_run() {
        let all = [&ORGS, &USERS, &POSTS];
        for (until, run) in [
            (None, &["orgs", "users", "posts"][..]),
            (Some("orgs"), &["orgs"]),
            (Some("users"), &["orgs", "users"]),
            (Some("posts"), &["orgs", "users", "posts"]),
        ] {
            assert_eq!(names(&all, until).as_deref(), Ok(run), "{until:?}");
        }
    }

    #[test]
    fn a_list_that_names_nothing_to_run_is_refused() {
        for (seeders, until, why) in [
            (
                &[][..],
                None,
                "`SeedModule` lists no seeder: write `providers = [PostsSeeder]` on it",
            ),
            (
                &[&POSTS, &ORGS, &OTHERS],
                Some("orgs"),
                "two seeders are named `posts`: rename one, since the rows its factories make are \
                 found again by that name",
            ),
            (
                &[&ORGS, &USERS],
                Some("s3cr3t"),
                "no seeder has that name: this binary runs orgs, users",
            ),
        ] {
            assert_eq!(names(seeders, until), Err(why.to_owned()));
        }
    }
}
