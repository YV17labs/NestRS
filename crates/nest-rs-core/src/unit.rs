//! The canonical names of the units of work the kernel opens.

use crate::operation_log::Unit;

/// One lifecycle hook, init or shutdown: no caller, so no edge dispatches it.
pub const HOOK: Unit =
    crate::unit!("lifecycle.hook", target: crate::target::LIFECYCLE, kind: Internal);

/// Work a binary of the app runs with its services, through [`App::system_unit`](crate::App::system_unit):
/// no caller, no edge.
pub const SYSTEM_UNIT: Unit =
    crate::unit!("lifecycle.system_unit", target: crate::target::LIFECYCLE, kind: Internal);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation_log::Kind;

    #[test]
    fn each_is_the_kernels_unit_on_its_own_target_with_no_edge() {
        for (unit, name) in [
            (HOOK, "lifecycle.hook"),
            (SYSTEM_UNIT, "lifecycle.system_unit"),
        ] {
            assert_eq!(
                (unit.name(), unit.target(), unit.kind(), unit.edge()),
                (name, crate::target::LIFECYCLE, Kind::Internal, None),
            );
            assert!(crate::__private::unit_opened_by(&unit, "nest-rs-core"));
            assert!(!crate::__private::unit_opened_by(&unit, "nest-rs-database"));
        }
    }
}
