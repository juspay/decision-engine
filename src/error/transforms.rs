error_transform!(super::StorageError => super::TestDBError);
impl<'a> From<&'a super::StorageError> for super::TestDBError {
    fn from(value: &'a super::StorageError) -> Self {
        match value {
            super::StorageError::DBPoolError | super::StorageError::PoolClientFailure => {
                Self::DBError
            }
            super::StorageError::FindError => Self::DBReadError,
            super::StorageError::InsertError => Self::DBWriteError,
            super::StorageError::DeleteError => Self::DBDeleteError,
            super::StorageError::DecryptionError
            | super::StorageError::EncryptionError
            | super::StorageError::NotFoundError => Self::UnknownError,
            super::StorageError::InitializationError => Self::UnknownError,
        }
    }
}

error_transform!(super::StorageError => super::FingerprintDBError);
impl<'a> From<&'a super::StorageError> for super::FingerprintDBError {
    fn from(value: &'a super::StorageError) -> Self {
        match value {
            super::StorageError::DBPoolError | super::StorageError::PoolClientFailure => {
                Self::DBError
            }
            super::StorageError::FindError | super::StorageError::NotFoundError => {
                Self::DBFilterError
            }
            super::StorageError::DecryptionError
            | super::StorageError::EncryptionError
            | super::StorageError::DeleteError => Self::UnknownError,
            super::StorageError::InsertError => Self::DBInsertError,
            super::StorageError::InitializationError => Self::DBInsertError,
        }
    }
}

error_transform!(super::CryptoError => super::FingerprintDBError);
impl<'a> From<&'a super::CryptoError> for super::FingerprintDBError {
    fn from(value: &'a super::CryptoError) -> Self {
        match value {
            super::CryptoError::SerdeJsonError(_)
            | super::CryptoError::JWError(_)
            | super::CryptoError::InvalidData(_)
            | super::CryptoError::NotImplemented
            | super::CryptoError::EncryptionError
            | super::CryptoError::DecryptionError => Self::UnknownError,
            super::CryptoError::EncodingError(_) => Self::EncodingError,
        }
    }
}

error_transform!(super::FingerprintDBError => super::ApiError);
impl<'a> From<&'a super::FingerprintDBError> for super::ApiError {
    fn from(value: &'a super::FingerprintDBError) -> Self {
        match value {
            super::FingerprintDBError::EncodingError => Self::EncodingError,
            super::FingerprintDBError::DBError => Self::DatabaseError,
            super::FingerprintDBError::DBFilterError => Self::RetrieveDataFailed("fingerprint"),
            super::FingerprintDBError::DBInsertError => Self::DatabaseInsertFailed("fingerprint"),
            super::FingerprintDBError::UnknownError => Self::UnknownError,
        }
    }
}

// -- API Error --

error_transform!(super::TestDBError => super::ApiError);
impl<'a> From<&'a super::TestDBError> for super::ApiError {
    fn from(value: &'a super::TestDBError) -> Self {
        match value {
            super::TestDBError::DBError => Self::DatabaseError,
            super::TestDBError::UnknownError => Self::UnknownError,
            super::TestDBError::DBWriteError => Self::DatabaseInsertFailed("TestFailed"),
            super::TestDBError::DBReadError => Self::RetrieveDataFailed("Test Failed"),
            super::TestDBError::DBDeleteError => Self::DatabaseDeleteFailed("Test Failed"),
        }
    }
}

error_transform!(super::CryptoError => super::ApiError);
impl<'a> From<&'a super::CryptoError> for super::ApiError {
    fn from(value: &'a super::CryptoError) -> Self {
        match value {
            super::CryptoError::SerdeJsonError(_) => Self::DecodingError,
            super::CryptoError::DecryptionError | super::CryptoError::JWError(_) => {
                Self::RequestMiddlewareError("Failed while encrypting/decrypting")
            }
            super::CryptoError::InvalidData(_) => Self::DecodingError,
            super::CryptoError::EncodingError(_) => Self::EncodingError,
            super::CryptoError::EncryptionError => {
                Self::ResponseMiddlewareError("Failed while encrypting response")
            }
            super::CryptoError::NotImplemented => Self::UnknownError,
        }
    }
}

error_transform!(super::StorageError => super::EntityDBError);
impl<'a> From<&'a super::StorageError> for super::EntityDBError {
    fn from(value: &'a super::StorageError) -> Self {
        match value {
            super::StorageError::DBPoolError | super::StorageError::PoolClientFailure => {
                Self::DBError
            }
            super::StorageError::FindError => Self::DBFilterError,
            super::StorageError::NotFoundError => Self::NotFoundError,
            super::StorageError::InitializationError => Self::NotFoundError,

            super::StorageError::DecryptionError
            | super::StorageError::EncryptionError
            | super::StorageError::DeleteError => Self::UnknownError,
            super::StorageError::InsertError => Self::DBInsertError,
        }
    }
}

error_transform!(super::CryptoError => super::EntityDBError);
impl<'a> From<&'a super::CryptoError> for super::EntityDBError {
    fn from(value: &'a super::CryptoError) -> Self {
        match value {
            super::CryptoError::SerdeJsonError(_)
            | super::CryptoError::JWError(_)
            | super::CryptoError::InvalidData(_)
            | super::CryptoError::NotImplemented
            | super::CryptoError::EncryptionError
            | super::CryptoError::DecryptionError
            | super::CryptoError::EncodingError(_) => Self::UnknownError,
        }
    }
}

error_transform!(super::EntityDBError => super::ApiError);
impl<'a> From<&'a super::EntityDBError> for super::ApiError {
    fn from(value: &'a super::EntityDBError) -> Self {
        match value {
            super::EntityDBError::DBError => Self::DatabaseError,
            super::EntityDBError::DBFilterError => Self::RetrieveDataFailed("entity"),
            super::EntityDBError::DBInsertError => Self::DatabaseInsertFailed("entity"),
            super::EntityDBError::UnknownError => Self::UnknownError,
            super::EntityDBError::NotFoundError => Self::NotFoundError,
        }
    }
}

error_transform!(super::KeyManagerError => super::ApiError);
impl<'a> From<&'a super::KeyManagerError> for super::ApiError {
    fn from(value: &'a super::KeyManagerError) -> Self {
        match value {
            super::KeyManagerError::KeyAddFailed => {
                Self::KeyManagerError("Failed to add key to the Key manager")
            }
            super::KeyManagerError::KeyTransferFailed => {
                Self::KeyManagerError("Failed to transfer the key to the Key manager")
            }
            super::KeyManagerError::EncryptionFailed => {
                Self::KeyManagerError("Failed to encrypt the data in the Key manager")
            }
            super::KeyManagerError::DecryptionFailed => {
                Self::KeyManagerError("Failed to decrypt the data in the Key manager")
            }
            super::KeyManagerError::DbError => Self::KeyManagerError("Database error"),
            super::KeyManagerError::ResponseDecodingFailed => {
                Self::KeyManagerError("Failed to deserialize from bytes")
            }
            super::KeyManagerError::Unauthorized => Self::TenantError("Invalid master key"),
        }
    }
}

error_transform!(super::EntityDBError => super::KeyManagerError);
impl<'a> From<&'a super::EntityDBError> for super::KeyManagerError {
    fn from(value: &'a super::EntityDBError) -> Self {
        match value {
            super::EntityDBError::DBError
            | super::EntityDBError::DBFilterError
            | super::EntityDBError::DBInsertError
            | super::EntityDBError::UnknownError
            | super::EntityDBError::NotFoundError => Self::DbError,
        }
    }
}

error_transform!(super::ApiClientError => super::KeyManagerHealthCheckError);
impl<'a> From<&'a super::ApiClientError> for super::KeyManagerHealthCheckError {
    fn from(value: &'a super::ApiClientError) -> Self {
        match value {
            super::ApiClientError::ClientConstructionFailed
            | super::ApiClientError::HeaderMapConstructionFailed
            | super::ApiClientError::IdentityParseFailed
            | super::ApiClientError::CertificateParseFailed { .. }
            | super::ApiClientError::UrlEncodingFailed
            | super::ApiClientError::RequestNotSent
            | super::ApiClientError::ResponseDecodingFailed
            | super::ApiClientError::BadRequest(_)
            | super::ApiClientError::Unexpected { .. }
            | super::ApiClientError::InternalServerError(_)
            | super::ApiClientError::Unauthorized(_) => Self::FailedToConnect,
        }
    }
}
