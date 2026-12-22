use nest_rs::core::module;
use nest_rs::http::{HttpConfig, HttpModule};
use nest_rs::seaorm::SeaOrmDatabaseModule;

use crate::chirps::ChirpsHttpModule;
use crate::controller::HelloController;
use crate::guard::BearerGuard;
use crate::interceptor::PassInterceptor;
use crate::service::HelloService;

#[module(
    imports = [
        HttpModule::for_root(HttpConfig { port: 3100, ..Default::default() }),
        SeaOrmDatabaseModule,
        ChirpsHttpModule,
    ],
    providers = [HelloService, BearerGuard, PassInterceptor, HelloController],
)]
pub struct SutModule;
