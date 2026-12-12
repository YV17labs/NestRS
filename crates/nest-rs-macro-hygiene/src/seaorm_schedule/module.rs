//! `#[module]` importing the schedule's Postgres binding, reached through
//! `nest_rs::seaorm`.

use nest_rs::core::module;
use nest_rs::seaorm::SeaOrmScheduleModule;

#[module(imports = [SeaOrmScheduleModule])]
pub struct MacroHygieneSeaOrmScheduleModule;
