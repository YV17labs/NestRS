use nest_rs::core::module;
use nest_rs::http::HttpModule;

use super::interceptor::AuditHttpInterceptor;

#[module(imports = [HttpModule], providers = [AuditHttpInterceptor])]
pub struct AuditHttpModule;
