//! Where the app's mailers read the files their mails name by a key (`mail` feature): the
//! client [`StorageModule`](crate::StorageModule) provides.

mod stored_files;

pub(crate) use stored_files::bind;
