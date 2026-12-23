-- Run once by the server's administrator, before the first install.
CREATE ROLE publish_owner LOGIN;
\password publish_owner
CREATE ROLE publish_app LOGIN;
\password publish_app
-- A managed server's administrator is no superuser, and gives a database to a role it is in.
GRANT publish_owner TO CURRENT_USER;
CREATE DATABASE publish OWNER publish_owner;
\connect publish
ALTER DEFAULT PRIVILEGES FOR ROLE publish_owner
  GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO publish_app;
