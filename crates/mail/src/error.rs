use crate::api::ApiError;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("mail database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("mail database is newer ({found}) than this app knows ({known})")]
    TooNew { found: i64, known: i64 },
    #[error("cannot create the mail database folder: {0}")]
    Folder(std::io::Error),
    #[error(transparent)]
    Api(#[from] ApiError),
}

impl Error {
    /// Nothing is wrong with the request: the network, a sign-in or Graph's throttling. The
    /// next sync tries again from the same place.
    pub fn transient(&self) -> bool {
        matches!(self, Error::Api(error) if error.transient())
    }
}
