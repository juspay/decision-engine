#[derive(Debug, thiserror::Error)]
pub enum TestDBError {
    #[error("Error while connecting to database")]
    DBError,
    #[error("Error while writing to database")]
    DBWriteError,
    #[error("Error while reading element in the database")]
    DBReadError,
    #[error("Error while deleting element in the database")]
    DBDeleteError,
    #[error("Unpredictable error occurred")]
    UnknownError,
}

#[derive(Debug, thiserror::Error)]
pub enum FingerprintDBError {
    #[error("Error while connecting to database")]
    DBError,
    #[error("Error while finding fingerprint record in the database")]
    DBFilterError,
    #[error("Error while inserting fingerprint record in the database")]
    DBInsertError,
    #[error("Unpredictable error occurred")]
    UnknownError,
    #[error("Error while encoding data")]
    EncodingError,
}

#[derive(Debug, thiserror::Error)]
pub enum EntityDBError {
    #[error("Error while connecting to database")]
    DBError,
    #[error("Error while finding entity record in the database")]
    DBFilterError,
    #[error("Error while inserting entity record in the database")]
    DBInsertError,
    #[error("Unpredictable error occurred")]
    UnknownError,
    #[error("Entity record not found in database")]
    NotFoundError,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum RuleConfigurationError {
    #[error("Storage error")]
    StorageError,
    #[error("Invalid Rule Configuration error")]
    InvalidRuleConfiguration,
    #[error("Merchant not found")]
    MerchantNotFound,
    #[error("Rule Configuration not found")]
    ConfigurationNotFound,
    #[error(" Rule Configuration already exists")]
    ConfigurationAlreadyExists,
    #[error("Failed to deserialize configuration")]
    DeserializationError,
    #[error("Debit routing not enabled for merchant")]
    DebitRoutingNotEnabled,
    /// A sub-level row names a payment method or type that is not Hyperswitch's.
    #[error("Invalid payment method: {0}")]
    InvalidPaymentMethod(String),
}

impl axum::response::IntoResponse for RuleConfigurationError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::StorageError => (
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Storage error".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::DeserializationError => (
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Failed to deserialize configuration".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::InvalidRuleConfiguration => (
                hyper::StatusCode::BAD_REQUEST,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Invalid routing rule configuration".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::InvalidPaymentMethod(detail) => (
                hyper::StatusCode::BAD_REQUEST,
                crate::custom_extractors::Json(crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    format!("Invalid payment method: {detail}"),
                    None,
                )),
            )
                .into_response(),
            Self::MerchantNotFound => (
                hyper::StatusCode::NOT_FOUND,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "MerchantId not found".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::ConfigurationNotFound => (
                hyper::StatusCode::NOT_FOUND,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Rule configuration not found".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::ConfigurationAlreadyExists => (
                hyper::StatusCode::BAD_REQUEST,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Rule configuration already exists".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::DebitRoutingNotEnabled => (
                hyper::StatusCode::FORBIDDEN,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_05,
                    "Debit routing not enabled for merchant".to_string(),
                    None,
                ),
            )
                .into_response(),
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum MerchantAccountConfigurationError {
    #[error("Storage error")]
    StorageError,
    #[error("Invalid Configuration error")]
    InvalidConfiguration,
    #[error("Merchant account not found")]
    MerchantNotFound,
    #[error("Merchant account already exists")]
    MerchantAlreadyExists,
    #[error("Merchant account deletion failed")]
    MerchantDeletionFailed,
    #[error("Merchant account insertion failed")]
    MerchantInsertionFailed,
    #[error("Unauthorized")]
    Unauthorized,
    #[error("Sub-merchants can only be added to an existing Decision Engine merchant, not to a sub-merchant or a Hyperswitch account")]
    InvalidSubMerchantParent,
    #[error("Merchant id must be 1-64 characters of letters, digits, '_' or '-'")]
    InvalidMerchantId,
}

impl axum::response::IntoResponse for MerchantAccountConfigurationError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::StorageError => (
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Storage error".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::InvalidConfiguration => (
                hyper::StatusCode::BAD_REQUEST,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Invalid merchant account configuration".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::MerchantNotFound => (
                hyper::StatusCode::NOT_FOUND,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "MerchantId not found".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::InvalidSubMerchantParent | Self::InvalidMerchantId => (
                hyper::StatusCode::BAD_REQUEST,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    self.to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::MerchantAlreadyExists => (
                hyper::StatusCode::BAD_REQUEST,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Merchant account already exists".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::MerchantDeletionFailed => (
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Merchant account deletion failed".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::MerchantInsertionFailed => (
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Merchant account insertion failed".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::Unauthorized => (
                hyper::StatusCode::UNAUTHORIZED,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Invalid or missing x-admin-secret header".to_string(),
                    None,
                ),
            )
                .into_response(),
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ApiKeyError {
    #[error("API key not found")]
    NotFound,
    #[error("API key creation failed")]
    CreationFailed,
    #[error("API key revocation failed")]
    RevocationFailed,
    #[error("Merchant not found")]
    MerchantNotFound,
    #[error("Storage error")]
    StorageError,
    #[error("Only a merchant admin can manage API keys")]
    Forbidden,
    #[error("Hyperswitch accounts do not use API keys")]
    HyperswitchSession,
}

impl axum::response::IntoResponse for ApiKeyError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::NotFound => (
                hyper::StatusCode::NOT_FOUND,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "API key not found".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::MerchantNotFound => (
                hyper::StatusCode::NOT_FOUND,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    "Merchant not found".to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::Forbidden | Self::HyperswitchSession => (
                hyper::StatusCode::FORBIDDEN,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    self.to_string(),
                    None,
                ),
            )
                .into_response(),
            Self::CreationFailed | Self::RevocationFailed | Self::StorageError => (
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                crate::error::ApiErrorResponse::new(
                    crate::error::error_codes::TE_04,
                    self.to_string(),
                    None,
                ),
            )
                .into_response(),
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum UserAuthError {
    #[error("Email already registered")]
    EmailAlreadyExists,
    #[error("User not found")]
    UserNotFound,
    #[error("Invalid password")]
    InvalidPassword,
    #[error("Password must be at least 10 characters long and include uppercase, lowercase, number, and special character")]
    WeakPassword,
    #[error("Account is inactive")]
    AccountInactive,
    #[error("Email not verified")]
    EmailNotVerified,
    #[error("Invalid or expired token")]
    InvalidToken,
    #[error("Storage error")]
    StorageError,
    /// The session's revocation status could not be read, so the session is refused for now
    /// without being treated as expired.
    #[error("Session could not be verified, try again shortly")]
    SessionCheckUnavailable,
    #[error("Token generation failed")]
    TokenGenerationFailed,
    #[error("Password hashing failed")]
    PasswordHashingFailed,
    #[error("Merchant not found")]
    MerchantNotFound,
    #[error("User is already a member of this merchant")]
    AlreadyMember,
    #[error("Insufficient permissions")]
    Forbidden,
    #[error("Invalid admin secret")]
    Unauthorized,
    #[error("Failed to send email")]
    EmailSendFailed,
    #[error("Invalid or expired verification token")]
    InvalidVerificationToken,
    #[error("Operation not supported for this session type")]
    UnsupportedOperation,
    #[error("Invalid or expired password reset token")]
    InvalidResetToken,
    #[error("Sub-merchants can only be added to a Decision Engine merchant, not to a sub-merchant or a Hyperswitch account")]
    InvalidSubMerchantParent,
    #[error("Two-factor authentication is not enabled")]
    TwoFactorDisabled,
    #[error("Two-factor authentication is already set up for this account")]
    TwoFactorAlreadyEnrolled,
    #[error("Two-factor authentication is not set up for this account")]
    TwoFactorNotEnrolled,
    #[error("Invalid authentication code")]
    InvalidTwoFactorCode,
    #[error("Too many attempts. Wait a few minutes and try again")]
    TooManyTwoFactorAttempts,
    #[error("This sign-in step has expired or is not available. Sign in again")]
    InvalidTwoFactorFlow,
    #[error("An email was sent moments ago. Wait a minute before asking for another")]
    EmailRecentlySent,
}

impl axum::response::IntoResponse for UserAuthError {
    fn into_response(self) -> axum::response::Response {
        let (status, message) = match &self {
            Self::EmailAlreadyExists => (hyper::StatusCode::CONFLICT, self.to_string()),
            Self::WeakPassword => (hyper::StatusCode::BAD_REQUEST, self.to_string()),
            Self::UserNotFound | Self::InvalidPassword => (
                hyper::StatusCode::UNAUTHORIZED,
                "Invalid email or password".to_string(),
            ),
            Self::AccountInactive => (hyper::StatusCode::FORBIDDEN, self.to_string()),
            Self::EmailNotVerified => (hyper::StatusCode::FORBIDDEN, self.to_string()),
            Self::InvalidToken => (hyper::StatusCode::UNAUTHORIZED, self.to_string()),
            Self::MerchantNotFound => (hyper::StatusCode::NOT_FOUND, self.to_string()),
            Self::AlreadyMember => (hyper::StatusCode::CONFLICT, self.to_string()),
            Self::Forbidden => (hyper::StatusCode::FORBIDDEN, self.to_string()),
            Self::Unauthorized => (hyper::StatusCode::UNAUTHORIZED, self.to_string()),
            Self::StorageError | Self::TokenGenerationFailed | Self::PasswordHashingFailed => {
                (hyper::StatusCode::INTERNAL_SERVER_ERROR, self.to_string())
            }
            Self::SessionCheckUnavailable => {
                (hyper::StatusCode::SERVICE_UNAVAILABLE, self.to_string())
            }
            Self::EmailSendFailed => (hyper::StatusCode::INTERNAL_SERVER_ERROR, self.to_string()),
            Self::InvalidVerificationToken => (hyper::StatusCode::BAD_REQUEST, self.to_string()),
            Self::UnsupportedOperation => (hyper::StatusCode::FORBIDDEN, self.to_string()),
            Self::InvalidResetToken => (hyper::StatusCode::BAD_REQUEST, self.to_string()),
            Self::InvalidSubMerchantParent => (hyper::StatusCode::BAD_REQUEST, self.to_string()),
            Self::TwoFactorDisabled => (hyper::StatusCode::NOT_FOUND, self.to_string()),
            Self::TwoFactorAlreadyEnrolled => (hyper::StatusCode::CONFLICT, self.to_string()),
            Self::TwoFactorNotEnrolled => (hyper::StatusCode::BAD_REQUEST, self.to_string()),
            Self::InvalidTwoFactorCode | Self::InvalidTwoFactorFlow => {
                (hyper::StatusCode::UNAUTHORIZED, self.to_string())
            }
            Self::TooManyTwoFactorAttempts | Self::EmailRecentlySent => {
                (hyper::StatusCode::TOO_MANY_REQUESTS, self.to_string())
            }
        };
        (
            status,
            crate::error::ApiErrorResponse::new(crate::error::error_codes::TE_04, message, None),
        )
            .into_response()
    }
}

pub trait NotFoundError {
    fn is_not_found(&self) -> bool;
}

impl NotFoundError for super::ContainerError<EntityDBError> {
    fn is_not_found(&self) -> bool {
        matches!(self.error.current_context(), EntityDBError::NotFoundError)
    }
}
