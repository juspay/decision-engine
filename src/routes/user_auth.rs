use crate::app::{get_tenant_app_state, APP_STATE};
use crate::auth::{self, TokenType};
use crate::custom_extractors::Json;
use crate::error::{self, ContainerError, ResultContainerExt, UserAuthError};
use crate::generics::Repository;
use crate::storage::types::{db_bool, is_set};
use crate::storage::types::{
    MerchantAccountNew, NewUser, NewUserMerchant, User, UserEmailVerifiedUpdate, UserMerchant,
    UserMerchantIdUpdate,
};
use crate::types::merchant::hierarchy::{self, GrantLevel, ScopeGrant};
use crate::types::merchant::merchant_account::load_merchant_by_merchant_id;
use crate::utils::date_time;
use axum::extract::Query;
use axum::http::HeaderMap;
use diesel::{BoolExpressionMethods, ExpressionMethods};
use error_stack::ResultExt;
use masking::{PeekInterface, Secret};
use serde::{Deserialize, Serialize};

use crate::storage::backend::schema::users::dsl;

use crate::storage::backend::schema::user_merchants::dsl as um_dsl;

const JWT_DENYLIST_PREFIX: &str = "jwt_revoked:";

/// Per-user cutoff in unix seconds. Tokens issued before it are refused.
const JWT_VALID_AFTER_PREFIX: &str = "jwt_valid_after:";

/// One-time SSO handoff codes (HS → DE merchant redirect). The code — never a session token —
/// is what travels in the redirect URL; it is single-use and short-lived.
const HS_SSO_CODE_PREFIX: &str = "hs_sso_code:";
const HS_SSO_CODE_TTL_SECONDS: i64 = 60;

diesel::define_sql_function!(fn lower(x: diesel::sql_types::Text) -> diesel::sql_types::Text);

/// An email as accounts are keyed: trimmed and lowercased. Every request that names an account by
/// email is read through this, and lookups compare against `lower(email)`, so `Admin@x.com` and
/// `admin@x.com` are one account — never a second one that the case-insensitive super-admin
/// roster would also admit.
fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

fn deserialize_email<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(|email| normalize_email(&email))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SignupRequest {
    #[serde(deserialize_with = "deserialize_email")]
    pub email: String,
    pub password: Secret<String>,
    pub merchant_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LoginRequest {
    #[serde(deserialize_with = "deserialize_email")]
    pub email: String,
    pub password: Secret<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateMerchantRequest {
    pub merchant_name: String,
    /// Creates a sub-merchant of this merchant instead of a standalone one. Only its admins may.
    #[serde(default)]
    pub parent_merchant_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SwitchMerchantRequest {
    pub merchant_id: String,
}

/// One scope a session can switch to, as the dashboard's picker sees it.
///
/// `merchant_id` is the routing scope (an HS profile, for scopes that came from one) and
/// `merchant_name` is its flat one-line label. The `hs_*` and `profile_name` fields carry the same
/// scope split into its account-tree levels, so the picker can group and search by level instead of
/// re-parsing the label. They are absent for a scope with no Hyperswitch ancestry — every DE-native
/// merchant — which is why every one of them is optional.
///
/// A sub-merchant carries `parent_merchant_id` instead, and follows its merchant in the list.
#[derive(Debug, Serialize, Clone)]
pub struct MerchantInfo {
    pub merchant_id: String,
    pub merchant_name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_merchant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs_merchant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs_merchant_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs_org_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs_org_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: Secret<String>,
    pub user_id: String,
    pub email: String,
    pub merchant_id: String,
    pub role: String,
    pub merchants: Vec<MerchantInfo>,
}

#[derive(Debug, Serialize)]
pub struct MeResponse {
    pub user_id: String,
    pub email: String,
    pub merchant_id: String,
    pub role: String,
    pub email_verified: bool,
    pub merchants: Vec<MerchantInfo>,
    /// This user's email is on the platform super-admin roster, so the dashboard should offer the
    /// "enter any merchant" control. UX hint only — the backend re-authorizes on every action.
    pub is_super_admin: bool,
    /// The current session is a super-admin viewing another merchant (drives the banner + Exit).
    pub is_super_admin_view: bool,
    /// What this session may do. Drives which controls the dashboard offers — the middleware is
    /// what actually refuses a request, so this is presentation, never the guard.
    pub permissions: Vec<auth::Permission>,
    /// Where `merchant_id` sits in the Hyperswitch account tree, when it came from one, so the
    /// dashboard can show org → merchant → profile instead of a bare scope id. Absent for
    /// DE-native merchants and for profiles that have not been synced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy: Option<crate::types::merchant::hierarchy::Hierarchy>,
    /// Recovery codes the user has left, when they have set up two-factor authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_codes_remaining: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct CreateMerchantResponse {
    pub token: Secret<String>,
    pub merchant_id: String,
    pub merchant_name: String,
    pub merchants: Vec<MerchantInfo>,
}

const EMAIL_VERIFICATION_PREFIX: &str = "email_verification:";
const EMAIL_VERIFICATION_TTL_SECONDS: i64 = 86400; // 24 hours
const PENDING_SIGNUP_PREFIX: &str = "pending_signup:";
const PENDING_SIGNUP_TTL_SECONDS: i64 = 300; // 5 minutes
const PASSWORD_RESET_PREFIX: &str = "password_reset:";
const PASSWORD_RESET_TTL_SECONDS: i64 = 3600; // 1 hour
const MAGIC_LINK_PREFIX: &str = "magic_link:";
const MAGIC_LINK_TTL_SECONDS: i64 = 900; // 15 minutes

#[axum::debug_handler]
pub async fn signup(
    headers: HeaderMap,
    Json(payload): Json<SignupRequest>,
) -> Result<Json<SignupResponse>, error::ContainerError<UserAuthError>> {
    let app_state = get_tenant_app_state().await;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let admin_secret_ok = global_config.admin_secret.presented_in(&headers);

    if global_config.user_auth.signup_requires_admin_secret && !admin_secret_ok {
        return Err(error::ContainerError::from(UserAuthError::Unauthorized));
    }

    let existing = User::find_all(&app_state.db, lower(dsl::email).eq(payload.email.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    if !existing.is_empty() {
        return Err(error::ContainerError::from(
            UserAuthError::EmailAlreadyExists,
        ));
    }

    auth::validate_password_strength(payload.password.peek())
        .change_context(UserAuthError::WeakPassword)?;

    let password_hash = auth::hash_password(payload.password.peek())
        .change_context(UserAuthError::PasswordHashingFailed)?;

    let user_id = uuid::Uuid::new_v4().to_string();
    let now = date_time::now();

    let requested_merchant_id = payload
        .merchant_id
        .as_ref()
        .map(|merchant_id| merchant_id.trim())
        .filter(|merchant_id| !merchant_id.is_empty())
        .map(str::to_string);

    if let Some(merchant_id) = requested_merchant_id.as_ref() {
        if !admin_secret_ok {
            return Err(error::ContainerError::from(UserAuthError::Forbidden));
        }

        use crate::storage::backend::schema::merchant_account::dsl as ma_dsl;

        let existing_merchant = crate::storage::types::MerchantAccount::find_all(
            &app_state.db,
            ma_dsl::merchant_id.eq(Some(merchant_id.clone())),
        )
        .await
        .change_error(UserAuthError::StorageError)?;

        if existing_merchant.is_empty() {
            return Err(error::ContainerError::from(UserAuthError::MerchantNotFound));
        }
    }

    if global_config.user_auth.email_verification_enabled {
        let token = uuid::Uuid::new_v4().to_string();
        let redis_key = format!("{}{}", EMAIL_VERIFICATION_PREFIX, token);
        let pending_key = format!("{}{}", PENDING_SIGNUP_PREFIX, payload.email);

        let verification_url = format!(
            "{}/verify-email?token={}",
            global_config.email.base_url, token
        );

        // Acquire a short-lived NX lock to prevent concurrent duplicate signups
        // for the same email from each racing past the DB uniqueness check above.
        let acquired = app_state
            .redis_conn
            .set_key_if_not_exists(&pending_key, "1", PENDING_SIGNUP_TTL_SECONDS)
            .await
            .change_context(UserAuthError::StorageError)?;
        if !acquired {
            return Err(error::ContainerError::from(
                UserAuthError::EmailAlreadyExists,
            ));
        }

        let email_client = APP_STATE
            .get()
            .map(|s| s.email_client.clone())
            .ok_or(UserAuthError::StorageError)?;

        // Send the email before any DB or Redis writes so that a delivery failure
        // leaves no records behind and the user can retry registration immediately.
        let send_result = email_client
            .send_email(
                crate::email::templates::EmailVerificationTemplate {
                    user_email: payload.email.clone(),
                    verification_url,
                }
                .into_message(),
            )
            .await;
        if send_result.is_err() {
            let _ = app_state.redis_conn.delete_key(&pending_key).await;
        }
        send_result.change_context(UserAuthError::EmailSendFailed)?;

        // Write the verification token before creating DB records so that if a
        // DB insert fails the token does not reference a non-existent user.
        let token_result = app_state
            .redis_conn
            .set_key_with_ttl(&redis_key, &user_id, EMAIL_VERIFICATION_TTL_SECONDS)
            .await;
        if token_result.is_err() {
            let _ = app_state.redis_conn.delete_key(&pending_key).await;
        }
        token_result.change_context(UserAuthError::StorageError)?;

        let new_user = NewUser {
            user_id: user_id.clone(),
            email: payload.email.clone(),
            password_hash,
            merchant_id: requested_merchant_id.clone(),
            role: "admin".to_string(),
            is_active: db_bool(true),
            email_verified: db_bool(false),
            created_at: now,
        };

        let user_insert_result = crate::generics::generic_insert(&app_state.db, new_user).await;
        if user_insert_result.is_err() {
            let _ = app_state.redis_conn.delete_key(&redis_key).await;
            let _ = app_state.redis_conn.delete_key(&pending_key).await;
        }
        user_insert_result.change_context(UserAuthError::StorageError)?;

        if let Some(merchant_id) = requested_merchant_id.as_ref() {
            let new_user_merchant = NewUserMerchant {
                user_id: user_id.clone(),
                merchant_id: merchant_id.clone(),
                role: "admin".to_string(),
                created_at: now,
            };

            let merchant_insert_result =
                crate::generics::generic_insert(&app_state.db, new_user_merchant).await;
            if merchant_insert_result.is_err() {
                let conn = app_state.db.get_conn().await.ok();
                if let Some(conn) = conn {
                    let _ = crate::generics::generic_delete::<
                        <User as diesel::associations::HasTable>::Table,
                        _,
                    >(&conn, dsl::user_id.eq(user_id.clone()))
                    .await;
                }
                let _ = app_state.redis_conn.delete_key(&redis_key).await;
                let _ = app_state.redis_conn.delete_key(&pending_key).await;
            }
            merchant_insert_result.change_context(UserAuthError::StorageError)?;
        }

        let _ = app_state.redis_conn.delete_key(&pending_key).await;

        return Ok(Json(SignupResponse::VerificationPending(
            SignupVerificationPendingResponse {
                message: "Account created. Please check your email to verify your address before logging in.".to_string(),
                email_verification_required: true,
            },
        )));
    }

    let new_user = NewUser {
        user_id: user_id.clone(),
        email: payload.email.clone(),
        password_hash,
        merchant_id: requested_merchant_id.clone(),
        role: "admin".to_string(),
        is_active: db_bool(true),
        email_verified: db_bool(true),
        created_at: now,
    };

    crate::generics::generic_insert(&app_state.db, new_user)
        .await
        .change_context(UserAuthError::StorageError)?;

    if let Some(merchant_id) = requested_merchant_id.as_ref() {
        let new_user_merchant = NewUserMerchant {
            user_id: user_id.clone(),
            merchant_id: merchant_id.clone(),
            role: "admin".to_string(),
            created_at: now,
        };

        crate::generics::generic_insert(&app_state.db, new_user_merchant)
            .await
            .change_context(UserAuthError::StorageError)?;
    }

    // Where two-factor authentication is required, a new account signs in the way any other does:
    // it verifies its email and enrols before it is issued a session.
    if global_config.user_auth.two_factor_auth.mode == crate::config::TwoFactorMode::Required {
        let user = User::find_all(&app_state.db, dsl::user_id.eq(user_id.clone()))
            .await
            .change_error(UserAuthError::StorageError)?
            .pop()
            .ok_or(UserAuthError::StorageError)?;
        if let Some(challenge) =
            super::two_factor_auth::login_challenge(&app_state, &global_config, &user).await?
        {
            return Ok(Json(SignupResponse::TwoFactorRequired(challenge)));
        }
    }

    let token = auth::generate_jwt(
        &user_id,
        &payload.email,
        requested_merchant_id.as_deref().unwrap_or(""),
        "admin",
        TokenType::Standard,
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    let merchants = fetch_user_merchants(&app_state, &user_id).await?;

    Ok(Json(SignupResponse::Authenticated(AuthResponse {
        token: Secret::new(token),
        user_id,
        email: payload.email,
        merchant_id: requested_merchant_id.unwrap_or_default(),
        role: "admin".to_string(),
        merchants,
    })))
}

/// A password login's answer: a session, or the second factor it still needs.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum LoginResponse {
    Authenticated(AuthResponse),
    TwoFactorRequired(super::two_factor_auth::TwoFactorChallenge),
}

#[axum::debug_handler]
pub async fn login(
    Json(payload): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, error::ContainerError<UserAuthError>> {
    let app_state = get_tenant_app_state().await;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;
    global_config.user_auth.require_password_login()?;

    let mut users = User::find_all(&app_state.db, lower(dsl::email).eq(payload.email.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    // UserNotFound and InvalidPassword render as the same 401 in into_response, and an unknown
    // email still runs a bcrypt comparison, so neither the body nor the timing tells the two
    // apart. AccountInactive and EmailNotVerified stay distinct so the user knows which step to
    // take. Attempt rate is limited at the edge rather than in this handler — see public_routes
    // in app.rs, which carries no in-process limiter or lockout — so a deployment must put a rate
    // limit in front of the auth routes.
    let Some(user) = users.pop() else {
        auth::verify_password_for_unknown_user(payload.password.peek());
        return Err(error::ContainerError::from(UserAuthError::UserNotFound));
    };

    if !user.is_active() {
        return Err(error::ContainerError::from(UserAuthError::AccountInactive));
    }

    let email_verified = is_set(user.email_verified);
    if global_config.user_auth.email_verification_enabled && !email_verified {
        return Err(error::ContainerError::from(UserAuthError::EmailNotVerified));
    }

    if !auth::verify_password(payload.password.peek(), &user.password_hash)
        .change_context(UserAuthError::StorageError)?
    {
        return Err(error::ContainerError::from(UserAuthError::InvalidPassword));
    }

    if let Some(challenge) =
        super::two_factor_auth::login_challenge(&app_state, &global_config, &user).await?
    {
        return Ok(Json(LoginResponse::TwoFactorRequired(challenge)));
    }

    Ok(Json(LoginResponse::Authenticated(
        issue_session(&app_state, &global_config, user).await?,
    )))
}

/// The standard session a user gets once sign-in is complete: on their home merchant, or the
/// first they belong to.
pub(crate) async fn issue_session(
    app_state: &crate::app::TenantAppState,
    global_config: &crate::config::GlobalConfig,
    user: User,
) -> Result<AuthResponse, error::ContainerError<UserAuthError>> {
    let merchants = fetch_user_merchants(app_state, &user.user_id).await?;
    let active_merchant_id = user.merchant_id.clone().unwrap_or_else(|| {
        merchants
            .first()
            .map(|m| m.merchant_id.clone())
            .unwrap_or_default()
    });
    let role = role_on(&merchants, &active_merchant_id, &user.role);

    let token = auth::generate_jwt(
        &user.user_id,
        &user.email,
        &active_merchant_id,
        &role,
        TokenType::Standard,
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    Ok(AuthResponse {
        token: Secret::new(token),
        user_id: user.user_id,
        email: user.email,
        merchant_id: active_merchant_id,
        role,
        merchants,
    })
}

#[axum::debug_handler]
pub async fn create_merchant(
    headers: HeaderMap,
    Json(payload): Json<CreateMerchantRequest>,
) -> Result<Json<CreateMerchantResponse>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    // Only a full standard account session may create a merchant. HS-redirect sessions have no
    // real user row (would attach to a phantom user); super-admin-view sessions are scoped to
    // viewing someone else's merchant and must not mint merchants under the admin's own account.
    if claims.token_type != TokenType::Standard {
        return Err(error::ContainerError::from(
            UserAuthError::UnsupportedOperation,
        ));
    }

    let app_state = get_tenant_app_state().await;

    let parent = payload.parent_merchant_id.clone();
    if let Some(parent_id) = &parent {
        ensure_can_add_sub_merchant(&app_state, &claims.user_id, parent_id).await?;
    }

    // A sub-merchant is a merchant like any other, and is named like one.
    let merchant_id = format!(
        "merchant_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    let now = date_time::now();

    let new_merchant = MerchantAccountNew {
        merchant_id: Some(merchant_id.clone()),
        merchant_name: Some(payload.merchant_name.clone()),
        date_created: now,
        use_code_for_gateway_priority: crate::storage::types::BitBoolWrite(false),
        gateway_success_rate_based_decider_input: None,
        internal_metadata: None,
        enabled: crate::storage::types::BitBoolWrite(true),
        parent_merchant_id: parent.clone(),
    };

    crate::generics::generic_insert(&app_state.db, new_merchant)
        .await
        .change_context(UserAuthError::StorageError)?;

    // A sub-merchant takes its members from its merchant, so it gets no membership of its own, and the
    // creator — an admin of that merchant — is an admin of it.
    if parent.is_some() {
        let merchants = fetch_user_merchants(&app_state, &claims.user_id).await?;
        let new_token = auth::generate_jwt(
            &claims.user_id,
            &claims.email,
            &merchant_id,
            "admin",
            TokenType::Standard,
            global_config.user_auth.jwt_secret.peek(),
            global_config.user_auth.jwt_expiry_seconds,
        )
        .change_context(UserAuthError::TokenGenerationFailed)?;
        return Ok(Json(CreateMerchantResponse {
            token: Secret::new(new_token),
            merchant_id,
            merchant_name: payload.merchant_name,
            merchants,
        }));
    }

    let new_user_merchant = NewUserMerchant {
        user_id: claims.user_id.clone(),
        merchant_id: merchant_id.clone(),
        role: "admin".to_string(),
        created_at: now,
    };

    crate::generics::generic_insert(&app_state.db, new_user_merchant)
        .await
        .change_context(UserAuthError::StorageError)?;

    // Update users.merchant_id to the newly created merchant
    {
        use crate::storage::backend::schema::users::dsl as u_dsl;

        User::update_where(
            &app_state.db,
            u_dsl::user_id.eq(claims.user_id.clone()),
            UserMerchantIdUpdate {
                merchant_id: Some(merchant_id.clone()),
            },
        )
        .await
        .change_context(UserAuthError::StorageError)?;
    }

    let merchants = fetch_user_merchants(&app_state, &claims.user_id).await?;

    // The token is for the merchant just created, where the user holds the admin membership
    // inserted above.
    let new_token = auth::generate_jwt(
        &claims.user_id,
        &claims.email,
        &merchant_id,
        "admin",
        TokenType::Standard,
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    Ok(Json(CreateMerchantResponse {
        token: Secret::new(new_token),
        merchant_id,
        merchant_name: payload.merchant_name,
        merchants,
    }))
}

#[axum::debug_handler]
pub async fn list_merchants(
    headers: HeaderMap,
) -> Result<Json<Vec<MerchantInfo>>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;
    let app_state = get_tenant_app_state().await;

    let merchants = fetch_user_merchants(&app_state, &claims.user_id).await?;
    Ok(Json(merchants))
}

#[axum::debug_handler]
pub async fn switch_merchant(
    headers: HeaderMap,
    Json(payload): Json<SwitchMerchantRequest>,
) -> Result<Json<AuthResponse>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    // A standard session moves within its DE memberships; a handed-over or super-admin-view one
    // moves within the node it was granted. Exit is unaffected by switching: it rebuilds the
    // admin's own session from the user id and the roster, neither of which a switch changes.
    match claims.token_type {
        TokenType::Standard => switch_within_memberships(claims, payload, &global_config).await,
        TokenType::HsRedirect | TokenType::SuperAdminView => {
            switch_within_grant(claims, payload, &global_config).await
        }
    }
}

async fn switch_within_memberships(
    claims: auth::JwtClaims,
    payload: SwitchMerchantRequest,
    global_config: &crate::config::GlobalConfig,
) -> Result<Json<AuthResponse>, error::ContainerError<UserAuthError>> {
    let app_state = get_tenant_app_state().await;

    let merchants = fetch_user_merchants(&app_state, &claims.user_id).await?;
    let target = merchants
        .iter()
        .find(|m| m.merchant_id == payload.merchant_id)
        .ok_or_else(|| error::ContainerError::from(UserAuthError::MerchantNotFound))?;

    let new_token = auth::generate_jwt(
        &claims.user_id,
        &claims.email,
        &target.merchant_id,
        &target.role,
        TokenType::Standard,
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    Ok(Json(AuthResponse {
        token: Secret::new(new_token),
        user_id: claims.user_id,
        email: claims.email,
        merchant_id: target.merchant_id.clone(),
        role: target.role.clone(),
        merchants,
    }))
}

/// Moves a handed-over session to another scope under the node Hyperswitch granted it.
async fn switch_within_grant(
    claims: auth::JwtClaims,
    payload: SwitchMerchantRequest,
    global_config: &crate::config::GlobalConfig,
) -> Result<Json<AuthResponse>, error::ContainerError<UserAuthError>> {
    let grant = grant_of(&claims);

    // Re-resolved against the tree on every switch rather than trusted from the token, so a scope
    // moved out from under the granted node stops being reachable at the next attempt.
    if !hierarchy::grant_covers(&grant, &payload.merchant_id).await {
        return Err(error::ContainerError::from(UserAuthError::Forbidden));
    }

    // Carry the original expiry instead of restarting the clock, so switching cannot extend a
    // handed-over session past the lifetime Hyperswitch gave it. The token verified above, so this
    // is always positive.
    let remaining = claims.exp.saturating_sub(unix_now());

    let new_token = auth::generate_scoped_jwt(
        &claims.user_id,
        &claims.email,
        &payload.merchant_id,
        &claims.role,
        // Kept as it was, so a super-admin view stays one — and stays able to Exit — rather than
        // turning into a handed-over session by moving inside itself.
        claims.token_type,
        Some(&grant),
        // Carried forward, so a limited session cannot switch its way into more.
        claims.perms.as_deref(),
        global_config.user_auth.jwt_secret.peek(),
        remaining,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    let merchants = granted_merchants(&grant, &claims.role).await;

    Ok(Json(AuthResponse {
        token: Secret::new(new_token),
        user_id: claims.user_id,
        email: claims.email,
        merchant_id: payload.merchant_id,
        role: claims.role,
        merchants,
    }))
}

/// Seconds since the Unix epoch. A clock before the epoch reads as 0, which only ever shortens a
/// derived expiry.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: Secret<String>,
    pub new_password: Secret<String>,
}

#[derive(Debug, Serialize)]
pub struct ChangePasswordResponse {
    pub message: String,
    /// Replaces the caller's token, which the change revoked along with every other session.
    pub token: Secret<String>,
}

#[axum::debug_handler]
pub async fn change_password(
    headers: HeaderMap,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<Json<ChangePasswordResponse>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;
    global_config.user_auth.require_password_login()?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    // Account management requires a full standard session. A super-admin-view session acts on
    // another merchant's dashboard and must never touch the admin's own credentials from there.
    if claims.token_type != TokenType::Standard {
        return Err(error::ContainerError::from(
            UserAuthError::UnsupportedOperation,
        ));
    }

    let app_state = get_tenant_app_state().await;

    let mut users = User::find_all(&app_state.db, dsl::user_id.eq(claims.sub.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    let user = users.pop().ok_or(UserAuthError::UserNotFound)?;

    if !auth::verify_password(payload.current_password.peek(), &user.password_hash)
        .change_context(UserAuthError::StorageError)?
    {
        return Err(error::ContainerError::from(UserAuthError::InvalidPassword));
    }

    auth::validate_password_strength(payload.new_password.peek())
        .change_context(UserAuthError::WeakPassword)?;

    let new_hash = auth::hash_password(payload.new_password.peek())
        .change_context(UserAuthError::PasswordHashingFailed)?;

    // Revoke first so a failure leaves the old password with no sessions rather than the new
    // password with a stolen one
    revoke_user_sessions(&app_state, &global_config, &claims.sub).await?;

    User::update_where(
        &app_state.db,
        dsl::user_id.eq(claims.sub),
        crate::storage::types::UserPasswordUpdate {
            password_hash: new_hash,
        },
    )
    .await
    .change_context(UserAuthError::StorageError)?;

    // Issued after the cutoff, so it survives the revocation above
    let token = auth::generate_jwt(
        &claims.user_id,
        &claims.email,
        &claims.merchant_id,
        &claims.role,
        TokenType::Standard,
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    Ok(Json(ChangePasswordResponse {
        message: "Password updated successfully.".to_string(),
        token: Secret::new(token),
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct InviteMemberRequest {
    #[serde(deserialize_with = "deserialize_email")]
    pub email: String,
    pub role: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InviteMemberResponse {
    pub email: String,
    pub is_new_user: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<Secret<String>>,
    pub role: String,
}

#[derive(Debug, Serialize)]
pub struct MemberInfo {
    pub user_id: String,
    pub email: String,
    pub role: String,
}

/// Signup response — authenticated (no verification needed), pending email verification, or
/// continuing into two-factor enrolment
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum SignupResponse {
    Authenticated(AuthResponse),
    VerificationPending(SignupVerificationPendingResponse),
    TwoFactorRequired(super::two_factor_auth::TwoFactorChallenge),
}

#[derive(Debug, Serialize)]
pub struct SignupVerificationPendingResponse {
    pub message: String,
    pub email_verification_required: bool,
}

#[derive(Debug, Serialize)]
pub struct VerifyEmailResponse {
    pub message: String,
}

#[axum::debug_handler]
pub async fn invite_member(
    headers: HeaderMap,
    Json(payload): Json<InviteMemberRequest>,
) -> Result<
    (
        [(axum::http::HeaderName, &'static str); 1],
        Json<InviteMemberResponse>,
    ),
    error::ContainerError<UserAuthError>,
> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    // Only a full standard session may manage identity. HS-redirect tokens could otherwise mint
    // persistent real accounts from a leaked short-lived token; a super-admin-view session must not
    // add members to a merchant it is merely inspecting.
    if claims.token_type != TokenType::Standard {
        return Err(error::ContainerError::from(
            UserAuthError::UnsupportedOperation,
        ));
    }

    if claims.role != "admin" {
        return Err(error::ContainerError::from(UserAuthError::Forbidden));
    }

    let role = match payload.role.as_deref().unwrap_or("member") {
        "admin" => "admin".to_string(),
        _ => "member".to_string(),
    };

    let app_state = get_tenant_app_state().await;
    // Members belong to the merchant: from inside a sub-merchant, this is its parent's.
    let merchant_id = membership_owner(&claims.merchant_id).await;

    use crate::storage::backend::schema::merchant_account::dsl as ma_dsl;

    let merchant_name = crate::storage::types::MerchantAccount::find_all(
        &app_state.db,
        ma_dsl::merchant_id.eq(Some(merchant_id.clone())),
    )
    .await
    .change_error(UserAuthError::StorageError)?
    .into_iter()
    .next()
    .and_then(|m| m.merchant_name)
    .unwrap_or_else(|| merchant_id.clone());

    let existing_users = User::find_all(&app_state.db, lower(dsl::email).eq(payload.email.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    let now = date_time::now();

    if let Some(existing_user) = existing_users.into_iter().next() {
        // Check if already a member
        let existing_membership = UserMerchant::find_all(
            &app_state.db,
            um_dsl::user_id
                .eq(existing_user.user_id.clone())
                .and(um_dsl::merchant_id.eq(merchant_id.clone())),
        )
        .await
        .change_error(UserAuthError::StorageError)?;

        if !existing_membership.is_empty() {
            return Err(error::ContainerError::from(UserAuthError::AlreadyMember));
        }

        let new_user_merchant = NewUserMerchant {
            user_id: existing_user.user_id.clone(),
            merchant_id: merchant_id.clone(),
            role: role.clone(),
            created_at: now,
        };

        crate::generics::generic_insert(&app_state.db, new_user_merchant)
            .await
            .change_context(UserAuthError::StorageError)?;

        let email_config = &global_config.email;
        if email_config.is_active() {
            let email_client = APP_STATE
                .get()
                .map(|s| s.email_client.clone())
                .ok_or(UserAuthError::StorageError)?;

            let email_msg = crate::email::templates::MemberAddedTemplate {
                user_email: existing_user.email.clone(),
                merchant_name: merchant_name.clone(),
                base_url: email_config.base_url.clone(),
            }
            .into_message();

            if let Err(err) = email_client.send_email(email_msg).await {
                crate::logger::warn!(
                    to = %existing_user.email,
                    error = ?err,
                    "Failed to send member-added notification email"
                );
            }
        }

        Ok((
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(InviteMemberResponse {
                email: existing_user.email,
                is_new_user: false,
                password: None,
                role,
            }),
        ))
    } else {
        // Create new user with generated password
        let generated_password = generate_random_password();

        let password_hash = auth::hash_password(&generated_password)
            .change_context(UserAuthError::PasswordHashingFailed)?;

        let user_id = uuid::Uuid::new_v4().to_string();

        let new_user = NewUser {
            user_id: user_id.clone(),
            email: payload.email.clone(),
            password_hash,
            merchant_id: None,
            role: role.clone(),
            is_active: db_bool(true),
            email_verified: db_bool(true),
            created_at: now,
        };

        crate::generics::generic_insert(&app_state.db, new_user)
            .await
            .change_context(UserAuthError::StorageError)?;

        let new_user_merchant = NewUserMerchant {
            user_id: user_id.clone(),
            merchant_id: merchant_id.clone(),
            role: role.clone(),
            created_at: now,
        };

        if crate::generics::generic_insert(&app_state.db, new_user_merchant)
            .await
            .is_err()
        {
            // Compensating delete: remove orphaned user if membership insert fails
            let conn = app_state.db.get_conn().await.ok();
            if let Some(conn) = conn {
                let _ = crate::generics::generic_delete::<
                    <User as diesel::associations::HasTable>::Table,
                    _,
                >(&conn, dsl::user_id.eq(user_id.clone()))
                .await;
            }
            return Err(error::ContainerError::from(UserAuthError::StorageError));
        }

        let email_config = &global_config.email;
        let emailed = if email_config.is_active() {
            let email_client = APP_STATE
                .get()
                .map(|s| s.email_client.clone())
                .ok_or(UserAuthError::StorageError)?;

            let email_msg = crate::email::templates::InviteUserTemplate {
                user_email: payload.email.clone(),
                merchant_name: merchant_name.clone(),
                temporary_password: global_config
                    .user_auth
                    .password_login_enabled
                    .then(|| generated_password.clone()),
                base_url: email_config.base_url.clone(),
            }
            .into_message();

            match email_client.send_email(email_msg).await {
                Ok(_) => true,
                Err(err) => {
                    crate::logger::warn!(
                        to = %payload.email,
                        error = ?err,
                        "Failed to send invite email; returning the password to the inviting admin"
                    );
                    false
                }
            }
        } else {
            false
        };

        // The temporary password reaches the new member by email. Only when that email was not
        // sent does the inviting admin receive it, to pass on themselves.
        Ok((
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(InviteMemberResponse {
                email: payload.email,
                is_new_user: true,
                password: (!emailed && global_config.user_auth.password_login_enabled)
                    .then(|| Secret::new(generated_password)),
                role,
            }),
        ))
    }
}

#[axum::debug_handler]
pub async fn list_members(
    headers: HeaderMap,
) -> Result<Json<Vec<MemberInfo>>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;
    let app_state = get_tenant_app_state().await;
    // Members belong to the merchant: from inside a sub-merchant, this is its parent's.
    let merchant_id = membership_owner(&claims.merchant_id).await;

    let memberships =
        UserMerchant::find_all(&app_state.db, um_dsl::merchant_id.eq(merchant_id.clone()))
            .await
            .change_error(UserAuthError::StorageError)?;

    let user_ids: Vec<String> = memberships.iter().map(|m| m.user_id.clone()).collect();

    let users = if user_ids.is_empty() {
        Vec::new()
    } else {
        User::find_all(&app_state.db, dsl::user_id.eq_any(user_ids))
            .await
            .change_error(UserAuthError::StorageError)?
    };

    let users_by_id: std::collections::HashMap<String, User> =
        users.into_iter().map(|u| (u.user_id.clone(), u)).collect();

    let members = memberships
        .into_iter()
        .filter_map(|membership| {
            users_by_id.get(&membership.user_id).map(|user| MemberInfo {
                user_id: user.user_id.clone(),
                email: user.email.clone(),
                role: membership.role,
            })
        })
        .collect();

    Ok(Json(members))
}

fn generate_random_password() -> String {
    use rand::Rng;
    // thread_rng in rand 0.8 is ChaCha12 seeded and reseeded from the OS, a CSPRNG
    // Safe for generating secrets
    let mut rng = rand::thread_rng();
    let uppercase = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let lowercase = b"abcdefghijklmnopqrstuvwxyz";
    let digits = b"0123456789";
    let special = b"!@#$%^&*";

    let mut password = vec![
        uppercase[rng.gen_range(0..uppercase.len())] as char,
        lowercase[rng.gen_range(0..lowercase.len())] as char,
        digits[rng.gen_range(0..digits.len())] as char,
        special[rng.gen_range(0..special.len())] as char,
    ];

    let all: Vec<u8> = [
        uppercase.as_ref(),
        lowercase.as_ref(),
        digits.as_ref(),
        special.as_ref(),
    ]
    .concat();
    for _ in 0..12 {
        password.push(all[rng.gen_range(0..all.len())] as char);
    }

    use rand::seq::SliceRandom;
    password.shuffle(&mut rng);
    password.into_iter().collect()
}

#[axum::debug_handler]
pub async fn logout(
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = auth::verify_jwt(token, global_config.user_auth.jwt_secret.peek())
        .change_context(UserAuthError::InvalidToken)?;

    let app_state = get_tenant_app_state().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .change_error(UserAuthError::StorageError)?
        .as_secs();
    let remaining_ttl = claims.exp.saturating_sub(now) as i64;

    // The token is refused only once its jti is on the denylist, so logout succeeds only if that
    // write does; otherwise the client is told, and the session stays usable until it retries.
    if remaining_ttl > 0 {
        let deny_key = format!("{}{}", JWT_DENYLIST_PREFIX, claims.jti);
        app_state
            .redis_conn
            .set_key_with_ttl(&deny_key, "1", remaining_ttl)
            .await
            .inspect_err(|error| {
                crate::logger::error!(
                    ?error,
                    "Logout failed: could not add the session to the denylist"
                );
            })
            .change_context(UserAuthError::StorageError)?;
        broadcast_logout(&claims.jti).await;
    }

    Ok(Json(
        serde_json::json!({ "message": "Logged out successfully" }),
    ))
}

#[axum::debug_handler]
pub async fn me(
    headers: HeaderMap,
) -> Result<Json<MeResponse>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;
    // Resolved exactly as the middleware resolves it, so the controls the dashboard offers and the
    // requests it would actually be refused on never disagree.
    let permissions = claims.permissions(global_config.user_auth.require_explicit_permissions);

    if claims.token_type == TokenType::HsRedirect {
        // A session handed over from Hyperswitch has no DE user behind it, so both the account
        // context and the switcher come from the tree: the scope's own ancestry, and the scopes
        // under the node the handoff granted. A profile grant yields the one scope it already sits
        // on, which is the pre-grant behaviour.
        let hierarchy = hierarchy_of_scope(&claims.merchant_id).await;
        let merchants = granted_merchants(&grant_of(&claims), &claims.role).await;
        return Ok(Json(MeResponse {
            user_id: claims.user_id,
            email: claims.email,
            merchant_id: claims.merchant_id,
            role: claims.role,
            email_verified: true,
            merchants,
            is_super_admin: false,
            is_super_admin_view: false,
            permissions,
            hierarchy,
            recovery_codes_remaining: None,
        }));
    }

    let app_state = get_tenant_app_state().await;

    let mut users = User::find_all(&app_state.db, dsl::user_id.eq(claims.user_id.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    let user = users.pop().ok_or(UserAuthError::UserNotFound)?;
    // A session carrying a grant lists what that grant reaches; one without lists the user's own
    // memberships. A super-admin view is the first case — its own memberships are the admin's
    // home account, which is not where the session is and not what it can move between.
    let merchants = match claims.grant.as_ref() {
        Some(grant) => granted_merchants(grant, &user.role).await,
        None => fetch_user_merchants(&app_state, &user.user_id).await?,
    };
    let hierarchy = hierarchy_of_scope(&claims.merchant_id).await;
    let recovery_codes_remaining = crate::routes::two_factor_auth::recovery_codes_remaining(&user);

    Ok(Json(MeResponse {
        user_id: user.user_id,
        // Roster is keyed off the signed `email` claim, not the DB row, so the check matches the
        // identity the rest of this session authorizes against.
        is_super_admin: is_super_admin(&global_config, &claims),
        is_super_admin_view: claims.token_type == TokenType::SuperAdminView,
        permissions,
        email: user.email,
        merchant_id: claims.merchant_id,
        // The role the session's token carries, which is what its requests are checked against.
        role: claims.role,
        email_verified: is_set(user.email_verified),
        recovery_codes_remaining,
        merchants,
        hierarchy,
    }))
}

/// The Hyperswitch ancestry stored on `scope_id`, or `None` when it has none.
///
/// Never fails the caller: a scope that does not exist, or one whose metadata cannot be parsed,
/// is reported as having no ancestry. This sits on the session path, where losing the whole
/// response over a display-only field would be a poor trade.
async fn hierarchy_of_scope(
    scope_id: &str,
) -> Option<crate::types::merchant::hierarchy::Hierarchy> {
    let account =
        crate::types::merchant::merchant_account::load_merchant_by_merchant_id(scope_id.to_owned())
            .await?;
    crate::types::merchant::hierarchy::of_account(&account)
}

/// What a super-admin view session may move between, once inside.
///
/// The organization of the scope entered, so the admin can reach its sibling profiles without
/// returning to look each one up by ID. This widens the session rather than narrowing it: entry
/// is authorized by the roster and reaches any merchant at all, and lookup still does, so the
/// grant decides only what the switcher offers from here — not what the admin can enter.
///
/// A scope with no ancestry has no organization to name. That is every DE-native merchant, and
/// every scope Hyperswitch has not synced yet, so it is the ordinary case rather than an error:
/// the session stays on the one scope, which is what a view session was before grants existed.
fn view_grant(
    scope_id: &str,
    hierarchy: Option<&crate::types::merchant::hierarchy::Hierarchy>,
) -> ScopeGrant {
    match hierarchy {
        Some(hierarchy) => ScopeGrant {
            level: GrantLevel::Org,
            id: hierarchy.hs_org_id.clone(),
        },
        None => ScopeGrant::profile(scope_id),
    }
}

/// Whether `claims` belongs to a platform super admin.
///
/// Two conditions, both checked here rather than at the call sites. The session must be one DE
/// issued against a real account — a standard session, or the view session a super admin is
/// already inside — and its email must be on the roster (compared case-insensitively; emails are
/// not).
///
/// The session-type half is the important one, and it lives here so a later caller cannot omit it.
/// A session handed over from Hyperswitch carries that user's real email, which may well be on the
/// roster: platform super admins tend to hold Hyperswitch logins too. Such a session must never be
/// able to enter another merchant, and the only thing standing between it and the roster is this
/// check — so it belongs at the one point every caller goes through, not repeated at each of them.
fn is_super_admin(global_config: &crate::config::GlobalConfig, claims: &auth::JwtClaims) -> bool {
    roster_admits(&global_config.user_auth.super_admin_emails, claims)
}

/// The roster decision itself, taking the list rather than the whole config so it can be tested.
fn roster_admits(roster: &[String], claims: &auth::JwtClaims) -> bool {
    match claims.token_type {
        TokenType::Standard | TokenType::SuperAdminView => {}
        TokenType::HsRedirect => return false,
    }

    !claims.email.is_empty()
        && roster
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&claims.email))
}

/// The role a session on `merchant_id` holds: the user's membership there (a sub-merchant carries
/// its merchant's), or `fallback` for a user with no membership on it.
fn role_on(merchants: &[MerchantInfo], merchant_id: &str, fallback: &str) -> String {
    merchants
        .iter()
        .find(|m| m.merchant_id == merchant_id)
        .map_or(fallback, |m| m.role.as_str())
        .to_string()
}

async fn fetch_user_merchants(
    app_state: &crate::app::TenantAppState,
    user_id: &String,
) -> Result<Vec<MerchantInfo>, ContainerError<UserAuthError>> {
    use crate::storage::backend::schema::merchant_account::dsl as ma_dsl;

    let user_merchant_rows =
        UserMerchant::find_all(&app_state.db, um_dsl::user_id.eq(user_id.clone()))
            .await
            .change_error(UserAuthError::StorageError)?;

    let mut result = Vec::new();
    for um in user_merchant_rows {
        let mut accounts = crate::storage::types::MerchantAccount::find_all(
            &app_state.db,
            ma_dsl::merchant_id.eq(Some(um.merchant_id.clone())),
        )
        .await
        .change_error(UserAuthError::StorageError)?;

        let account = accounts.pop();
        let name = account
            .as_ref()
            .and_then(|a| a.merchant_name.clone())
            .unwrap_or_else(|| um.merchant_id.clone());
        // Ancestry rides along on the row already fetched, so the picker can place a synced scope
        // in its account tree. A DE-native merchant has none, and stays a bare one-level entry.
        let ancestry = account
            .as_ref()
            .and_then(|a| hierarchy::from_internal_metadata(a.internal_metadata.as_deref()));

        result.push(MerchantInfo {
            merchant_id: um.merchant_id.clone(),
            merchant_name: name,
            role: um.role.clone(),
            parent_merchant_id: account.as_ref().and_then(|a| a.parent_merchant_id.clone()),
            profile_name: ancestry.as_ref().and_then(|h| h.profile_name.clone()),
            hs_merchant_id: ancestry.as_ref().map(|h| h.hs_merchant_id.clone()),
            hs_merchant_name: ancestry.as_ref().and_then(|h| h.hs_merchant_name.clone()),
            hs_org_id: ancestry.as_ref().map(|h| h.hs_org_id.clone()),
            hs_org_name: ancestry.as_ref().and_then(|h| h.hs_org_name.clone()),
        });

        // A merchant's sub-merchants follow it, with the role held on the merchant: a sub-merchant has no
        // members of its own.
        let mut sub_merchants = crate::storage::types::MerchantAccount::find_all(
            &app_state.db,
            ma_dsl::parent_merchant_id.eq(Some(um.merchant_id.clone())),
        )
        .await
        .change_error(UserAuthError::StorageError)?;
        sub_merchants.sort_by_key(|sub| sub.date_created);
        for sub in sub_merchants {
            let Some(sub_id) = sub.merchant_id else {
                continue;
            };
            result.push(MerchantInfo {
                merchant_name: sub.merchant_name.unwrap_or_else(|| sub_id.clone()),
                merchant_id: sub_id,
                role: um.role.clone(),
                parent_merchant_id: Some(um.merchant_id.clone()),
                profile_name: None,
                hs_merchant_id: None,
                hs_merchant_name: None,
                hs_org_id: None,
                hs_org_name: None,
            });
        }
    }
    // A membership held directly on a sub-merchant would list it twice; the first entry stands.
    let mut seen = std::collections::HashSet::new();
    result.retain(|merchant| seen.insert(merchant.merchant_id.clone()));
    Ok(result)
}

/// The merchant that holds the memberships for `merchant_id`: its parent when it is a sub-merchant,
/// which has no members of its own.
async fn membership_owner(merchant_id: &str) -> String {
    load_merchant_by_merchant_id(merchant_id.to_string())
        .await
        .and_then(|account| account.parentMerchantId)
        .unwrap_or_else(|| merchant_id.to_string())
}

/// Refuses a sub-merchant under `parent_id` unless `user_id` is an admin of it, and it is a Decision
/// Engine merchant: not itself a sub-merchant, and not synced from Hyperswitch, whose tree is managed
/// there.
async fn ensure_can_add_sub_merchant(
    app_state: &crate::app::TenantAppState,
    user_id: &str,
    parent_id: &str,
) -> Result<(), ContainerError<UserAuthError>> {
    // Checked on the merchant that holds the memberships, so Acme's admin naming one of Acme's
    // sub-merchants hears why it cannot be a parent, while anyone else is simply refused.
    let is_admin = UserMerchant::find_all(
        &app_state.db,
        um_dsl::user_id
            .eq(user_id.to_owned())
            .and(um_dsl::merchant_id.eq(membership_owner(parent_id).await))
            .and(um_dsl::role.eq("admin")),
    )
    .await
    .change_error(UserAuthError::StorageError)?
    .into_iter()
    .next()
    .is_some();
    if !is_admin {
        return Err(error::ContainerError::from(UserAuthError::Forbidden));
    }
    let parent = load_merchant_by_merchant_id(parent_id.to_owned())
        .await
        .ok_or_else(|| error::ContainerError::from(UserAuthError::MerchantNotFound))?;
    if parent.parentMerchantId.is_some() || hierarchy::of_account(&parent).is_some() {
        return Err(error::ContainerError::from(
            UserAuthError::InvalidSubMerchantParent,
        ));
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ForgotPasswordRequest {
    #[serde(deserialize_with = "deserialize_email")]
    pub email: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ResetPasswordRequest {
    pub token: Secret<String>,
    pub new_password: Secret<String>,
}

#[derive(Debug, Serialize)]
pub struct MessageResponse {
    pub message: String,
}

/// Generic message returned by `forgot_password` regardless of whether the email
/// exists — this prevents attackers from using the endpoint to enumerate accounts.
const FORGOT_PASSWORD_GENERIC_MESSAGE: &str =
    "If an account exists for that email, a password reset link has been sent.";

#[axum::debug_handler]
pub async fn forgot_password(
    Json(payload): Json<ForgotPasswordRequest>,
) -> Result<Json<MessageResponse>, error::ContainerError<UserAuthError>> {
    let generic_ok = || {
        Ok(Json(MessageResponse {
            message: FORGOT_PASSWORD_GENERIC_MESSAGE.to_string(),
        }))
    };

    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;
    global_config.user_auth.require_password_login()?;

    // Without a configured email backend there is no way to deliver the reset link,
    // so short-circuit — but still return the generic response to avoid leaking that.
    if !global_config.email.is_active() {
        crate::logger::warn!(
            "forgot_password requested but no email backend is configured; skipping send"
        );
        return generic_ok();
    }

    let app_state = get_tenant_app_state().await;

    let mut users = User::find_all(&app_state.db, lower(dsl::email).eq(payload.email.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    let user = match users.pop() {
        Some(user) => user,
        // Unknown email — respond as if it succeeded so callers can't probe for accounts.
        None => return generic_ok(),
    };

    if !user.is_active() {
        return generic_ok();
    }

    let token = uuid::Uuid::new_v4().to_string();
    let redis_key = format!("{}{}", PASSWORD_RESET_PREFIX, token);
    let reset_url = format!(
        "{}/reset-password?token={}",
        global_config.email.base_url, token
    );

    app_state
        .redis_conn
        .set_key_with_ttl(&redis_key, &user.user_id, PASSWORD_RESET_TTL_SECONDS)
        .await
        .change_context(UserAuthError::StorageError)?;

    let email_client = APP_STATE
        .get()
        .map(|s| s.email_client.clone())
        .ok_or(UserAuthError::StorageError)?;

    let send_result = email_client
        .send_email(
            crate::email::templates::PasswordResetTemplate {
                user_email: user.email.clone(),
                reset_url,
            }
            .into_message(),
        )
        .await;

    if send_result.is_err() {
        // Drop the token so a failed send doesn't leave a dangling reset entry.
        let _ = app_state.redis_conn.delete_key(&redis_key).await;
        send_result.change_context(UserAuthError::EmailSendFailed)?;
    }

    generic_ok()
}

#[axum::debug_handler]
pub async fn reset_password(
    Json(payload): Json<ResetPasswordRequest>,
) -> Result<Json<MessageResponse>, error::ContainerError<UserAuthError>> {
    let app_state = get_tenant_app_state().await;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;
    global_config.user_auth.require_password_login()?;

    let redis_key = format!("{}{}", PASSWORD_RESET_PREFIX, payload.token.peek());

    // Validate and hash before touching the token so a weak password doesn't consume it.
    auth::validate_password_strength(payload.new_password.peek())
        .change_context(UserAuthError::WeakPassword)?;

    let new_hash = auth::hash_password(payload.new_password.peek())
        .change_context(UserAuthError::PasswordHashingFailed)?;

    // Single-use token: GETDEL consumes it atomically, so concurrent requests carrying the
    // same token can't both read it and reset the password twice.
    let user_id = app_state
        .redis_conn
        .get_and_delete_key_string(&redis_key)
        .await
        .change_context(UserAuthError::StorageError)?
        .filter(|user_id| !user_id.is_empty())
        .ok_or(UserAuthError::InvalidResetToken)?;

    // A reset is how a compromised account is recovered, so it ends every existing session
    revoke_user_sessions(&app_state, &global_config, &user_id).await?;

    // The reset link only ever goes to the address on the account, and the token above is
    // single-use, so reaching this point proves the caller reads that mailbox — the same proof
    // the verification link asks for. Settling both here is what lets someone whose verification
    // token lapsed get back in: they reset, and the account is verified by the act of resetting.
    let rows_updated = User::update_where(
        &app_state.db,
        dsl::user_id.eq(user_id.clone()),
        crate::storage::types::UserPasswordResetUpdate {
            password_hash: new_hash,
            email_verified: db_bool(true),
        },
    )
    .await
    .change_context(UserAuthError::StorageError)?;

    if rows_updated == 0 {
        crate::logger::error!(user_id = %user_id, "Password reset matched 0 rows — user_id not found in DB");
        return Err(error::ContainerError::from(
            UserAuthError::InvalidResetToken,
        ));
    }

    Ok(Json(MessageResponse {
        message: "Password reset successfully. You can now sign in with your new password."
            .to_string(),
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VerifyEmailQuery {
    pub token: Secret<String>,
}

#[axum::debug_handler]
pub async fn verify_email(
    Query(query): Query<VerifyEmailQuery>,
) -> Result<Json<VerifyEmailResponse>, error::ContainerError<UserAuthError>> {
    let app_state = get_tenant_app_state().await;

    let redis_key = format!("{}{}", EMAIL_VERIFICATION_PREFIX, query.token.peek());

    let user_id = app_state
        .redis_conn
        .get_and_delete_key_string(&redis_key)
        .await
        .change_context(UserAuthError::StorageError)?
        .filter(|user_id| !user_id.is_empty())
        .ok_or(UserAuthError::InvalidVerificationToken)?;

    let rows_updated = User::update_where(
        &app_state.db,
        dsl::user_id.eq(user_id.clone()),
        UserEmailVerifiedUpdate {
            email_verified: db_bool(true),
        },
    )
    .await
    .change_context(UserAuthError::StorageError)?;

    if rows_updated == 0 {
        crate::logger::error!(user_id = %user_id, "Email verification update matched 0 rows — user_id not found in DB");
        return Err(error::ContainerError::from(
            UserAuthError::InvalidVerificationToken,
        ));
    }

    Ok(Json(VerifyEmailResponse {
        message: "Email verified successfully. You can now log in.".to_string(),
    }))
}

/// Lets the dashboard show the right sign-in form whatever it was built as.
#[derive(Debug, Serialize)]
pub struct AuthOptionsResponse {
    pub password_login_enabled: bool,
}

#[axum::debug_handler]
pub async fn auth_options(
) -> Result<Json<AuthOptionsResponse>, error::ContainerError<UserAuthError>> {
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;
    Ok(Json(AuthOptionsResponse {
        password_login_enabled: global_config.user_auth.password_login_enabled,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MagicLinkRequest {
    #[serde(deserialize_with = "deserialize_email")]
    pub email: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MagicLinkVerifyRequest {
    pub token: Secret<String>,
}

/// A magic link's answer: a session, or the second factor it still needs.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum MagicLinkResponse {
    Authenticated(AuthResponse),
    TwoFactorRequired(super::two_factor_auth::MagicLinkChallenge),
}

/// Same answer whether or not the account exists, so the endpoint cannot be used to find accounts.
#[axum::debug_handler]
pub async fn send_magic_link(
    Json(payload): Json<MagicLinkRequest>,
) -> Result<Json<MessageResponse>, error::ContainerError<UserAuthError>> {
    let (global_config, email_client) = APP_STATE
        .get()
        .map(|s| (s.global_config.clone(), s.email_client.clone()))
        .ok_or(UserAuthError::StorageError)?;
    let app_state = get_tenant_app_state().await;

    let message = format!("A magic link has been sent to {}", payload.email);
    let user = User::find_all(&app_state.db, lower(dsl::email).eq(payload.email.clone()))
        .await
        .change_error(UserAuthError::StorageError)?
        .pop();

    match user {
        None => email_client
            .send_email(
                crate::email::templates::InviteOnlySignupTemplate {
                    user_email: payload.email,
                }
                .into_message(),
            )
            .await
            .change_context(UserAuthError::EmailSendFailed)?,
        Some(user) if user.is_active() => {
            let token = uuid::Uuid::new_v4().to_string();
            let redis_key = format!("{MAGIC_LINK_PREFIX}{token}");
            app_state
                .redis_conn
                .set_key_with_ttl(&redis_key, &user.user_id, MAGIC_LINK_TTL_SECONDS)
                .await
                .change_context(UserAuthError::StorageError)?;

            let sent = email_client
                .send_email(
                    crate::email::templates::MagicLinkTemplate {
                        user_email: user.email,
                        sign_in_url: format!(
                            "{}/magic-link?token={token}",
                            global_config.email.base_url
                        ),
                    }
                    .into_message(),
                )
                .await;
            if sent.is_err() {
                // A link that never arrived should not stay redeemable.
                let _ = app_state.redis_conn.delete_key(&redis_key).await;
            }
            sent.change_context(UserAuthError::EmailSendFailed)?
        }
        Some(_) => {}
    }

    Ok(Json(MessageResponse { message }))
}

/// Opening the link proves the mailbox, so it also verifies the email.
#[axum::debug_handler]
pub async fn verify_magic_link(
    Json(payload): Json<MagicLinkVerifyRequest>,
) -> Result<Json<MagicLinkResponse>, error::ContainerError<UserAuthError>> {
    let app_state = get_tenant_app_state().await;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    // Single-use: GETDEL so two requests carrying one link cannot both sign in.
    let user_id = app_state
        .redis_conn
        .get_and_delete_key_string(&format!("{MAGIC_LINK_PREFIX}{}", payload.token.peek()))
        .await
        .change_context(UserAuthError::StorageError)?
        .filter(|user_id| !user_id.is_empty())
        .ok_or(UserAuthError::InvalidMagicLink)?;

    // An account deactivated after the link was sent gets the same answer as a stale link.
    let user = User::find_all(&app_state.db, dsl::user_id.eq(user_id.clone()))
        .await
        .change_error(UserAuthError::StorageError)?
        .pop()
        .filter(User::is_active)
        .ok_or(UserAuthError::InvalidMagicLink)?;

    User::update_where(
        &app_state.db,
        dsl::user_id.eq(user_id),
        UserEmailVerifiedUpdate {
            email_verified: db_bool(true),
        },
    )
    .await
    .change_context(UserAuthError::StorageError)?;

    let response =
        match super::two_factor_auth::magic_link_challenge(&app_state, &global_config, &user)
            .await?
        {
            Some(challenge) => MagicLinkResponse::TwoFactorRequired(challenge),
            None => MagicLinkResponse::Authenticated(
                issue_session(&app_state, &global_config, user).await?,
            ),
        };
    Ok(Json(response))
}

pub(crate) fn extract_bearer_token(
    headers: &HeaderMap,
) -> Result<&str, error::ContainerError<UserAuthError>> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| error::ContainerError::from(UserAuthError::InvalidToken))
}

pub async fn verify_jwt_not_revoked(
    token: &str,
    secret: &str,
) -> Result<auth::JwtClaims, ContainerError<UserAuthError>> {
    let claims = auth::verify_jwt(token, secret).change_context(UserAuthError::InvalidToken)?;

    // A token confirmed live stays trusted for the configured window, keeping the denylist read
    // off the hot path. Only that answer is cached, so the cache can let a session live slightly
    // too long but can never resurrect one that was refused.
    let cache_ttl_ms = APP_STATE
        .get()
        .map(|state| state.global_config.user_auth.jwt_revocation_cache_ttl_ms)
        .unwrap_or(0);

    if cache_ttl_ms > 0 && jwt_live_cache(cache_ttl_ms).get(&claims.jti).is_some() {
        return Ok(claims);
    }

    let app_state = get_tenant_app_state().await;
    let deny_key = format!("{}{}", JWT_DENYLIST_PREFIX, claims.jti);
    let valid_after_key = format!("{}{}", JWT_VALID_AFTER_PREFIX, claims.sub);
    // Absent keys answer `false` and `None`, so only a failed Redis call reaches the error arm.
    let (denied, valid_after) = tokio::join!(
        app_state.redis_conn.key_exists(&deny_key),
        app_state.redis_conn.get_key_opt::<u64>(&valid_after_key),
    );
    match (denied, valid_after) {
        // Logged out, or issued before the user's sessions were revoked. Refused and never cached.
        (Ok(true), _) => return Err(ContainerError::from(UserAuthError::InvalidToken)),
        (Ok(false), Ok(Some(cutoff))) if claims.iat < cutoff => {
            return Err(ContainerError::from(UserAuthError::InvalidToken));
        }
        // Confirmed live on both counts, the only answer worth remembering.
        (Ok(false), Ok(_)) => {
            if cache_ttl_ms > 0 {
                jwt_live_cache(cache_ttl_ms).store(claims.jti.clone(), true);
            }
        }
        // Either check unreadable. The token may have been revoked, so it is refused until
        // Redis answers again.
        (Err(err), _) | (_, Err(err)) => {
            crate::logger::warn!(error = ?err, "JWT revocation state unreadable; refusing the session");
            return Err(ContainerError::from(UserAuthError::SessionCheckUnavailable));
        }
    }

    Ok(claims)
}

/// Ends every session `user_id` holds now by refusing tokens issued before this second.
async fn revoke_user_sessions(
    app_state: &crate::app::TenantAppState,
    global_config: &crate::config::GlobalConfig,
    user_id: &str,
) -> Result<(), ContainerError<UserAuthError>> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .change_error(UserAuthError::StorageError)?
        .as_secs();
    let user_auth = &global_config.user_auth;
    // Outlives every token issued before now
    let ttl = user_auth
        .jwt_expiry_seconds
        .max(user_auth.hs_redirect_jwt_expiry_seconds)
        .max(1);
    let key = format!("{}{}", JWT_VALID_AFTER_PREFIX, user_id);
    app_state
        .redis_conn
        .set_key_with_ttl(&key, now, i64::try_from(ttl).unwrap_or(i64::MAX))
        .await
        .inspect_err(|error| {
            crate::logger::error!(?error, "Could not revoke the user's existing sessions");
        })
        .change_context(UserAuthError::StorageError)?;
    broadcast_sessions_revoked(user_id).await;
    Ok(())
}

static JWT_LIVE_CACHE: std::sync::OnceLock<crate::redis::mem_cache::TypedCache<bool>> =
    std::sync::OnceLock::new();

/// Tokens seen as not revoked, keyed by `jti`. Built on the first call, so the TTL is whatever
/// config held then — config is read once per process and never changes at runtime. Capacity is
/// sized for the concurrent sessions one process serves; entries expire on their own.
fn jwt_live_cache(ttl_ms: u64) -> &'static crate::redis::mem_cache::TypedCache<bool> {
    JWT_LIVE_CACHE.get_or_init(|| crate::redis::mem_cache::TypedCache::new(ttl_ms, 50_000))
}

/// Forget that `jti` was live on this pod. A no-op while the cache is unused.
pub(crate) fn evict_live_session(jti: &str) {
    if let Some(cache) = JWT_LIVE_CACHE.get() {
        cache.remove(jti);
    }
}

/// Forget every session seen live on this pod. A no-op while the cache is unused.
pub(crate) fn clear_live_sessions() {
    if let Some(cache) = JWT_LIVE_CACHE.get() {
        cache.clear();
    }
}

/// Whether this process caches live sessions, and so has copies other pods must drop.
fn live_cache_enabled() -> bool {
    APP_STATE
        .get()
        .is_some_and(|state| state.global_config.user_auth.jwt_revocation_cache_ttl_ms > 0)
}

/// Drop a logged-out session from every pod's live cache. Best effort, the cache TTL is the
/// backstop.
async fn broadcast_logout(jti: &str) {
    evict_live_session(jti);
    if live_cache_enabled() {
        crate::redis::invalidation::publish(crate::redis::invalidation::CacheKind::JwtRevoked(
            jti.to_string(),
        ))
        .await;
    }
}

/// Drop a user's sessions from every pod's live cache. Best effort, as `broadcast_logout`.
async fn broadcast_sessions_revoked(user_id: &str) {
    clear_live_sessions();
    if live_cache_enabled() {
        crate::redis::invalidation::publish(
            crate::redis::invalidation::CacheKind::SessionsRevoked(user_id.to_string()),
        )
        .await;
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AdminMerchantTokenRequest {
    pub merchant_id: String,
    /// How far the handed-over session may move, in Hyperswitch's terms — set from the entity type
    /// of the user who opened the handoff. Absent means profile-only, which is what every caller
    /// predating this field gets.
    #[serde(default)]
    pub grant_level: Option<GrantLevel>,
    /// The org or merchant ID `grant_level` names. Required for a merchant or org grant; a profile
    /// grant's node is `merchant_id`, so this is ignored there.
    #[serde(default)]
    pub grant_id: Option<String>,
    /// What the user may do — Hyperswitch sets these from its own routing permissions. Absent is
    /// resolved by `require_explicit_permissions`, so a Hyperswitch that does not send them yet
    /// keeps working.
    #[serde(default)]
    pub permissions: Option<Vec<auth::Permission>>,
    /// Who is being handed over, so the dashboard can name them rather than showing the scope id
    /// as the signed-in user. Display only: the session is authorized by its grant and
    /// permissions, and the super-admin roster is never consulted for a handed-over session.
    #[serde(default)]
    pub email: Option<String>,
}

/// What a one-time handoff code resolves to.
///
/// The bare-string form is what codes minted before grants existed carry; keeping it readable means
/// a deploy landing mid-handoff does not reject codes already in flight.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum HandoffCode {
    Scoped {
        merchant_id: String,
        grant: ScopeGrant,
        /// Absent on codes minted before permissions existed, and whenever the caller sends none.
        #[serde(default)]
        perms: Option<Vec<auth::Permission>>,
        #[serde(default)]
        email: Option<String>,
    },
    ProfileOnly(String),
}

impl HandoffCode {
    /// The scope the session lands on, the node it may move within, what it may do there, and
    /// who it belongs to.
    fn resolve(
        self,
    ) -> (
        String,
        ScopeGrant,
        Option<Vec<auth::Permission>>,
        Option<String>,
    ) {
        match self {
            Self::Scoped {
                merchant_id,
                grant,
                perms,
                email,
            } => (merchant_id, grant, perms, email),
            Self::ProfileOnly(merchant_id) => {
                let grant = ScopeGrant::profile(merchant_id.clone());
                (merchant_id, grant, None, None)
            }
        }
    }
}

/// The grant a session is operating under. Falls back to the scope it is already on, so a token
/// without one keeps exactly the access it has today.
fn grant_of(claims: &auth::JwtClaims) -> ScopeGrant {
    claims
        .grant
        .clone()
        .unwrap_or_else(|| ScopeGrant::profile(claims.merchant_id.clone()))
}

/// The scopes a grant covers, as switcher entries.
async fn granted_merchants(grant: &ScopeGrant, role: &str) -> Vec<MerchantInfo> {
    hierarchy::scopes_for_grant(grant)
        .await
        .into_iter()
        .map(|scope| MerchantInfo {
            merchant_name: switcher_label(&scope),
            merchant_id: scope.profile_id,
            role: role.to_string(),
            parent_merchant_id: None,
            profile_name: scope.profile_name,
            hs_merchant_id: scope.hs_merchant_id,
            hs_merchant_name: scope.hs_merchant_name,
            hs_org_id: scope.hs_org_id,
            hs_org_name: scope.hs_org_name,
        })
        .collect()
}

/// A picker label for one granted scope.
///
/// An org grant spans merchants, where profile names repeat — "default" under two merchants is the
/// common case — so the merchant name is carried alongside to keep the entries distinguishable.
/// An unsynced scope falls back to its ID rather than rendering as an empty row.
fn switcher_label(scope: &hierarchy::GrantedScope) -> String {
    match (&scope.hs_merchant_name, &scope.profile_name) {
        (Some(merchant), Some(profile)) => format!("{merchant} / {profile}"),
        (Some(merchant), None) => format!("{merchant} / {}", scope.profile_id),
        (None, Some(profile)) => profile.clone(),
        (None, None) => scope.profile_id.clone(),
    }
}

#[derive(Debug, Serialize)]
pub struct AdminMerchantCodeResponse {
    pub code: Secret<String>,
    pub expires_in: i64,
}

/// Server-to-server: HS calls this with the shared admin secret to obtain a short-lived,
/// single-use handoff *code* for a merchant. The code — never a session token — is what
/// travels in the redirect URL; the browser redeems it for the JWT via `exchange_merchant_token`.
/// Keeping the token out of the URL prevents it leaking to access logs, proxies, browser
/// history, and the `Referer` header.
#[axum::debug_handler]
pub async fn admin_merchant_token(
    Json(payload): Json<AdminMerchantTokenRequest>,
) -> Result<Json<AdminMerchantCodeResponse>, error::ContainerError<UserAuthError>> {
    // Verify the merchant actually exists in DE before issuing a code.
    load_merchant_by_merchant_id(payload.merchant_id.clone())
        .await
        .ok_or_else(|| error::ContainerError::from(UserAuthError::MerchantNotFound))?;

    // A merchant or org grant names a node above the landing scope, so it needs its own ID. Without
    // one there is nothing to expand, and silently narrowing to profile-only would hide the
    // caller's mistake behind a session that simply cannot switch.
    let grant = match payload.grant_level.unwrap_or(GrantLevel::Profile) {
        GrantLevel::Profile => ScopeGrant::profile(payload.merchant_id.clone()),
        level => {
            let id = payload
                .grant_id
                .clone()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| error::ContainerError::from(UserAuthError::Forbidden))?;
            ScopeGrant { level, id }
        }
    };

    let app_state = get_tenant_app_state().await;

    // Opaque, single-use code stored against the merchant and its grant. The JWT is *not* minted
    // here — it is minted only on redemption, so no session token is ever placed in a URL.
    let code = auth::generate_api_key();
    let code_key = format!("{}{}", HS_SSO_CODE_PREFIX, code);
    app_state
        .redis_conn
        .set_key_with_ttl(
            &code_key,
            HandoffCode::Scoped {
                merchant_id: payload.merchant_id.clone(),
                grant,
                perms: payload.permissions.clone(),
                email: payload.email.clone(),
            },
            HS_SSO_CODE_TTL_SECONDS,
        )
        .await
        .change_context(UserAuthError::StorageError)?;

    Ok(Json(AdminMerchantCodeResponse {
        code: Secret::new(code),
        expires_in: HS_SSO_CODE_TTL_SECONDS,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExchangeMerchantTokenRequest {
    pub code: Secret<String>,
}

/// Called by the DE SPA with the one-time code carried in the redirect URL. Atomically consumes
/// the code (single-use) and mints a short-lived `hs_redirect` session JWT scoped to the merchant.
#[axum::debug_handler]
pub async fn exchange_merchant_token(
    Json(payload): Json<ExchangeMerchantTokenRequest>,
) -> Result<Json<AuthResponse>, error::ContainerError<UserAuthError>> {
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let app_state = get_tenant_app_state().await;
    let code_key = format!("{}{}", HS_SSO_CODE_PREFIX, payload.code.peek());

    // GETDEL reads and consumes the code in one step, so of two concurrent redemptions only one
    // gets the grant back. A missing, expired, already-used or unreadable code is an invalid code
    // (401); only a failed Redis call is a server error.
    let (merchant_id, grant, perms, email) = app_state
        .redis_conn
        .get_and_delete_key::<HandoffCode>(&code_key)
        .await
        .map_err(|err| match err.current_context() {
            redis_interface::errors::RedisError::JsonDeserializationFailed => {
                UserAuthError::InvalidToken
            }
            _ => UserAuthError::StorageError,
        })?
        .ok_or(UserAuthError::InvalidToken)?
        .resolve();

    let synthetic_user_id = format!("hs_{}", merchant_id);

    let email = email.unwrap_or_default();
    let token = auth::generate_scoped_jwt(
        &synthetic_user_id,
        &email,
        &merchant_id,
        "admin",
        TokenType::HsRedirect,
        Some(&grant),
        perms.as_deref(),
        global_config.user_auth.jwt_secret.peek().as_str(),
        global_config.user_auth.hs_redirect_jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    let merchants = granted_merchants(&grant, "admin").await;

    Ok(Json(AuthResponse {
        token: Secret::new(token),
        user_id: synthetic_user_id,
        email,
        merchant_id,
        role: "admin".to_string(),
        merchants,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnterMerchantRequest {
    pub merchant_id: String,
}

/// Platform super-admin → view any merchant's dashboard by pasting its ID. The caller must present a
/// full standard session whose email is on the config roster. Mints a `super_admin_view` token
/// scoped to the target merchant while keeping the admin's own identity, so actions stay
/// attributable and the roster check on later actions still matches this admin.
#[axum::debug_handler]
pub async fn enter_merchant(
    headers: HeaderMap,
    Json(payload): Json<EnterMerchantRequest>,
) -> Result<Json<AuthResponse>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    // Entry is only from a full standard session. A view session must Exit first — re-entering from
    // one would strand the admin with no way back to their own session.
    if claims.token_type != TokenType::Standard {
        return Err(error::ContainerError::from(
            UserAuthError::UnsupportedOperation,
        ));
    }

    // Authorize live against the config roster (the source of truth), by email.
    if !is_super_admin(&global_config, &claims) {
        return Err(error::ContainerError::from(UserAuthError::Forbidden));
    }

    // A typo'd or unknown ID is a clean 404, not a token scoped to a merchant that isn't there.
    load_merchant_by_merchant_id(payload.merchant_id.clone())
        .await
        .ok_or_else(|| error::ContainerError::from(UserAuthError::MerchantNotFound))?;

    let grant = view_grant(
        &payload.merchant_id,
        hierarchy_of_scope(&payload.merchant_id).await.as_ref(),
    );

    let new_token = auth::generate_scoped_jwt(
        &claims.user_id,
        &claims.email,
        &payload.merchant_id,
        "admin",
        TokenType::SuperAdminView,
        Some(&grant),
        // Named rather than left absent, exactly as `generate_jwt` does, so the reading never
        // depends on the explicit-permissions flag for a session Decision Engine issued.
        Some(auth::KNOWN_PERMISSIONS),
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    Ok(Json(AuthResponse {
        token: Secret::new(new_token),
        user_id: claims.user_id,
        email: claims.email,
        merchant_id: payload.merchant_id,
        role: "admin".to_string(),
        merchants: vec![],
    }))
}

/// Ends a super-admin-view session and returns the admin to their own standard session. Obtainable
/// only from a valid `super_admin_view` token — itself minted from a rostered standard session — and
/// the roster is re-checked so a since-revoked admin can't mint a fresh standard session from it.
/// This grants nothing the admin couldn't get by logging in again; it just avoids a re-login.
#[axum::debug_handler]
pub async fn exit_merchant(
    headers: HeaderMap,
) -> Result<Json<AuthResponse>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    if claims.token_type != TokenType::SuperAdminView {
        return Err(error::ContainerError::from(
            UserAuthError::UnsupportedOperation,
        ));
    }
    if !is_super_admin(&global_config, &claims) {
        return Err(error::ContainerError::from(UserAuthError::Forbidden));
    }

    let app_state = get_tenant_app_state().await;

    let mut users = User::find_all(&app_state.db, dsl::user_id.eq(claims.user_id.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;
    let user = users.pop().ok_or(UserAuthError::UserNotFound)?;

    let merchants = fetch_user_merchants(&app_state, &user.user_id).await?;
    let home_merchant_id = user.merchant_id.clone().unwrap_or_else(|| {
        merchants
            .first()
            .map(|m| m.merchant_id.clone())
            .unwrap_or_default()
    });
    let role = role_on(&merchants, &home_merchant_id, &user.role);

    let new_token = auth::generate_jwt(
        &user.user_id,
        &user.email,
        &home_merchant_id,
        &role,
        TokenType::Standard,
        global_config.user_auth.jwt_secret.peek(),
        global_config.user_auth.jwt_expiry_seconds,
    )
    .change_context(UserAuthError::TokenGenerationFailed)?;

    Ok(Json(AuthResponse {
        token: Secret::new(new_token),
        user_id: user.user_id,
        email: user.email,
        merchant_id: home_merchant_id,
        role,
        merchants,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LookupRequest {
    pub query: String,
}

#[derive(Debug, Serialize)]
pub struct MerchantMember {
    pub email: String,
    pub role: String,
}

/// One scope a super-admin lookup found, with enough of its account tree to tell it apart.
///
/// `merchant_name` is the scope's own name, which for a synced scope is the profile name — and
/// profile names repeat across merchants, "default" most of all. The ancestry fields are what make
/// two identically named hits distinguishable, and are absent for a scope that has none.
#[derive(Debug, Serialize)]
pub struct MerchantLookupResult {
    pub merchant_id: String,
    pub merchant_name: String,
    pub members: Vec<MerchantMember>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs_merchant_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs_org_name: Option<String>,
}

/// Cap on lookup results — this is a "find the ID to enter" helper, not a full directory dump.
const MERCHANT_LOOKUP_LIMIT: usize = 25;

/// Minimum query length. A 1-character substring (e.g. "a" or "@") matches nearly every user and
/// merchant, and `find_all` has no DB-side LIMIT — so require a couple of characters to keep
/// a broad match from loading a huge row set. (Pushing a SQL LIMIT down is a follow-up.)
const MERCHANT_LOOKUP_MIN_QUERY_LEN: usize = 2;

/// Escape the LIKE/ILIKE wildcards so a user's `%` or `_` is matched literally rather than acting as
/// a wildcard. The default escape character is `\` on both MySQL and Postgres.
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Super-admin merchant lookup: one query string matched (case-insensitively, substring) against
/// both user email and merchant name, plus an exact merchant-id match. Returns the matching
/// merchants with their members so a super-admin can find the ID to enter from a person or company
/// name. Same gate as `enter_merchant` — a rostered standard session.
#[axum::debug_handler]
pub async fn lookup_merchants(
    headers: HeaderMap,
    Json(payload): Json<LookupRequest>,
) -> Result<Json<Vec<MerchantLookupResult>>, error::ContainerError<UserAuthError>> {
    let token = extract_bearer_token(&headers)?;
    let global_config = APP_STATE
        .get()
        .map(|s| s.global_config.clone())
        .ok_or(UserAuthError::StorageError)?;

    let claims = verify_jwt_not_revoked(token, global_config.user_auth.jwt_secret.peek()).await?;

    if claims.token_type != TokenType::Standard {
        return Err(error::ContainerError::from(
            UserAuthError::UnsupportedOperation,
        ));
    }
    if !is_super_admin(&global_config, &claims) {
        return Err(error::ContainerError::from(UserAuthError::Forbidden));
    }

    let query = payload.query.trim().to_string();
    if query.chars().count() < MERCHANT_LOOKUP_MIN_QUERY_LEN {
        return Ok(Json(vec![]));
    }

    use crate::storage::backend::schema::merchant_account::dsl as ma_dsl;

    // `.like`/`.ilike` live on different traits and only one backend has ILIKE, so the substring
    // predicates below are cfg-split; everything else is shared.
    #[cfg(feature = "postgres")]
    use diesel::PgTextExpressionMethods;
    #[cfg(feature = "mysql")]
    use diesel::TextExpressionMethods;

    use crate::storage::types::MerchantAccount;

    let app_state = get_tenant_app_state().await;
    let pattern = format!("%{}%", escape_like(&query));

    // 1. Users whose email matches → the merchants they belong to.
    #[cfg(feature = "mysql")]
    let matched_users = User::find_all(&app_state.db, dsl::email.like(pattern.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;
    #[cfg(feature = "postgres")]
    let matched_users = User::find_all(&app_state.db, dsl::email.ilike(pattern.clone()))
        .await
        .change_error(UserAuthError::StorageError)?;

    let matched_user_ids: Vec<String> = matched_users.into_iter().map(|u| u.user_id).collect();

    let people_memberships = if matched_user_ids.is_empty() {
        Vec::new()
    } else {
        UserMerchant::find_all(&app_state.db, um_dsl::user_id.eq_any(matched_user_ids))
            .await
            .change_error(UserAuthError::StorageError)?
    };

    // 2. Merchants whose name matches, or whose ID is exactly the query.
    #[cfg(feature = "mysql")]
    let matched_merchants = MerchantAccount::find_all(
        &app_state.db,
        ma_dsl::merchant_name
            .like(pattern.clone())
            .or(ma_dsl::merchant_id.eq(Some(query.clone()))),
    )
    .await
    .change_error(UserAuthError::StorageError)?;
    #[cfg(feature = "postgres")]
    let matched_merchants = MerchantAccount::find_all(
        &app_state.db,
        ma_dsl::merchant_name
            .ilike(pattern.clone())
            .or(ma_dsl::merchant_id.eq(Some(query.clone()))),
    )
    .await
    .change_error(UserAuthError::StorageError)?;

    // Merge into an order-preserving, deduped id list: direct merchant matches first, then merchants
    // reached via a matching person. Capped so a broad query can't return an unbounded set.
    let mut ordered_ids: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for merchant_id in matched_merchants
        .into_iter()
        .filter_map(|m| m.merchant_id)
        .chain(people_memberships.iter().map(|m| m.merchant_id.clone()))
    {
        if seen.insert(merchant_id.clone()) {
            ordered_ids.push(merchant_id);
            if ordered_ids.len() >= MERCHANT_LOOKUP_LIMIT {
                break;
            }
        }
    }

    if ordered_ids.is_empty() {
        return Ok(Json(vec![]));
    }

    // 3. Names for the result merchants, and the full membership of each (not just the matched
    // person) so the super-admin can confirm the target.
    let name_rows = MerchantAccount::find_all(
        &app_state.db,
        ma_dsl::merchant_id.eq_any(ordered_ids.iter().cloned().map(Some).collect::<Vec<_>>()),
    )
    .await
    .change_error(UserAuthError::StorageError)?;
    // Ancestry rides along on these same rows, so placing each hit in its account tree costs no
    // extra query.
    let account_by_id: std::collections::HashMap<
        String,
        (String, Option<crate::types::merchant::hierarchy::Hierarchy>),
    > = name_rows
        .into_iter()
        .filter_map(|m| {
            let ancestry = hierarchy::from_internal_metadata(m.internal_metadata.as_deref());
            m.merchant_id
                .clone()
                .map(|id| (id, (m.merchant_name.unwrap_or_default(), ancestry)))
        })
        .collect();

    let memberships = UserMerchant::find_all(
        &app_state.db,
        um_dsl::merchant_id.eq_any(ordered_ids.clone()),
    )
    .await
    .change_error(UserAuthError::StorageError)?;

    let member_user_ids: Vec<String> = memberships
        .iter()
        .map(|m| m.user_id.clone())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let member_users = if member_user_ids.is_empty() {
        Vec::new()
    } else {
        User::find_all(&app_state.db, dsl::user_id.eq_any(member_user_ids))
            .await
            .change_error(UserAuthError::StorageError)?
    };
    let email_by_user_id: std::collections::HashMap<String, String> = member_users
        .into_iter()
        .map(|u| (u.user_id, u.email))
        .collect();

    let results = ordered_ids
        .into_iter()
        .map(|merchant_id| {
            let members = memberships
                .iter()
                .filter(|m| m.merchant_id == merchant_id)
                .filter_map(|m| {
                    email_by_user_id
                        .get(&m.user_id)
                        .map(|email| MerchantMember {
                            email: email.clone(),
                            role: m.role.clone(),
                        })
                })
                .collect();
            let account = account_by_id.get(&merchant_id);
            let merchant_name = account
                .map(|(name, _)| name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| merchant_id.clone());
            let ancestry = account.and_then(|(_, h)| h.as_ref());
            MerchantLookupResult {
                merchant_id,
                merchant_name,
                members,
                hs_merchant_name: ancestry.and_then(|h| {
                    h.hs_merchant_name
                        .clone()
                        .or(Some(h.hs_merchant_id.clone()))
                }),
                hs_org_name: ancestry
                    .and_then(|h| h.hs_org_name.clone().or(Some(h.hs_org_id.clone()))),
            }
        })
        .collect();

    Ok(Json(results))
}

// These requests name no payment.
crate::impl_api_event_payload!(
    AdminMerchantTokenRequest,
    LoginRequest,
    ChangePasswordRequest,
    CreateMerchantRequest,
    EnterMerchantRequest,
    ExchangeMerchantTokenRequest,
    ForgotPasswordRequest,
    InviteMemberRequest,
    LookupRequest,
    MagicLinkRequest,
    MagicLinkVerifyRequest,
    ResetPasswordRequest,
    SignupRequest,
    SwitchMerchantRequest
);

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(
        profile_id: &str,
        profile_name: Option<&str>,
        merchant_name: Option<&str>,
    ) -> hierarchy::GrantedScope {
        hierarchy::GrantedScope {
            profile_id: profile_id.to_string(),
            profile_name: profile_name.map(str::to_string),
            hs_merchant_id: Some("merchant_id_1".to_string()),
            hs_merchant_name: merchant_name.map(str::to_string),
            hs_org_id: Some("org_abc".to_string()),
            hs_org_name: Some("Acme Group".to_string()),
        }
    }

    fn claims_for(token_type: TokenType, email: &str) -> auth::JwtClaims {
        auth::JwtClaims {
            sub: "u1".to_string(),
            user_id: "u1".to_string(),
            email: email.to_string(),
            merchant_id: "pro_1".to_string(),
            role: "admin".to_string(),
            token_type,
            jti: "jti".to_string(),
            exp: 0,
            iat: 0,
            grant: None,
            perms: None,
        }
    }

    fn membership(merchant_id: &str, role: &str) -> MerchantInfo {
        MerchantInfo {
            merchant_id: merchant_id.to_string(),
            merchant_name: merchant_id.to_string(),
            role: role.to_string(),
            parent_merchant_id: None,
            profile_name: None,
            hs_merchant_id: None,
            hs_merchant_name: None,
            hs_org_id: None,
            hs_org_name: None,
        }
    }

    #[test]
    fn a_session_takes_the_role_held_on_its_merchant() {
        // An invited member who later creates a merchant of their own: the user row says
        // "member", the membership on their own merchant says "admin".
        let merchants = [
            membership("theirs", "admin"),
            membership("invited_to", "member"),
        ];
        assert_eq!(role_on(&merchants, "theirs", "member"), "admin");
        // An admin elsewhere holds only the role granted on the merchant they were invited to.
        assert_eq!(role_on(&merchants, "invited_to", "admin"), "member");
        // No membership at all: the user row is all there is.
        assert_eq!(role_on(&[], "", "admin"), "admin");
    }

    #[test]
    fn a_handed_over_session_is_never_a_super_admin() {
        // The invariant this centralisation exists to hold. A session handed over from Hyperswitch
        // carries that user's real email, and a platform super admin may well also hold a
        // Hyperswitch login — so the roster would match. The session type is what refuses it.
        let roster = vec!["admin@example.com".to_string()];
        assert!(!roster_admits(
            &roster,
            &claims_for(TokenType::HsRedirect, "admin@example.com")
        ));
    }

    #[test]
    fn a_real_session_on_the_roster_is_a_super_admin() {
        let roster = vec!["admin@example.com".to_string()];
        assert!(roster_admits(
            &roster,
            &claims_for(TokenType::Standard, "admin@example.com")
        ));
        // A view session is already inside the feature and needs the roster re-checked to Exit.
        assert!(roster_admits(
            &roster,
            &claims_for(TokenType::SuperAdminView, "admin@example.com")
        ));
        // Emails are not case-sensitive.
        assert!(roster_admits(
            &roster,
            &claims_for(TokenType::Standard, "Admin@Example.COM")
        ));
    }

    #[test]
    fn an_off_roster_or_empty_email_is_never_a_super_admin() {
        let roster = vec!["admin@example.com".to_string()];
        assert!(!roster_admits(
            &roster,
            &claims_for(TokenType::Standard, "someone@example.com")
        ));
        assert!(!roster_admits(
            &roster,
            &claims_for(TokenType::Standard, "")
        ));
        // An empty roster admits nobody, however the session was issued.
        assert!(!roster_admits(
            &[],
            &claims_for(TokenType::Standard, "admin@example.com")
        ));
    }

    #[test]
    fn an_email_in_any_case_names_the_same_account() {
        for body in [
            r#"{"email":"TEST@Gmail.com","password":"x"}"#,
            r#"{"email":"  test@gmail.com ","password":"x"}"#,
        ] {
            let login: LoginRequest = serde_json::from_str(body).expect("request");
            assert_eq!(login.email, "test@gmail.com");
            let signup: SignupRequest = serde_json::from_str(body).expect("request");
            assert_eq!(signup.email, "test@gmail.com");
        }
        let invite: InviteMemberRequest =
            serde_json::from_str(r#"{"email":"Member@X.com"}"#).expect("request");
        assert_eq!(invite.email, "member@x.com");
        let forgot: ForgotPasswordRequest =
            serde_json::from_str(r#"{"email":"Member@X.com"}"#).expect("request");
        assert_eq!(forgot.email, "member@x.com");
        let magic: MagicLinkRequest =
            serde_json::from_str(r#"{"email":"Member@X.com"}"#).expect("request");
        assert_eq!(magic.email, "member@x.com");
    }

    #[test]
    fn a_bare_code_still_resolves_to_a_profile_grant() {
        // Codes minted before grants existed carry only the scope. They must stay redeemable, and
        // must land on exactly the access they had — the one profile, with no ability to switch.
        let entry: HandoffCode = serde_json::from_str(r#""pro_abc""#).expect("deserializes");
        let (merchant_id, grant, perms, email) = entry.resolve();

        assert_eq!(merchant_id, "pro_abc");
        assert_eq!(grant, ScopeGrant::profile("pro_abc"));
        assert_eq!(perms, None, "an old code names no permissions");
        assert_eq!(email, None, "an old code names no user");
    }

    #[test]
    fn entering_a_synced_scope_grants_its_organization() {
        // The point of the grant: an admin who entered one profile can reach the others beside it
        // without going back to look each one up.
        let hierarchy = crate::types::merchant::hierarchy::Hierarchy {
            v: 1,
            hs_org_id: "org_N1B6LBS3ufzHriAwZSAmd".to_string(),
            hs_org_name: None,
            hs_merchant_id: "merchant_1681193734270".to_string(),
            hs_merchant_name: Some("Test".to_string()),
            profile_name: None,
            synced_at: None,
        };
        let grant = view_grant("pro_E7pM8kGERopEKEhqwfWQ", Some(&hierarchy));
        assert_eq!(grant.level, GrantLevel::Org);
        assert_eq!(grant.id, "org_N1B6LBS3ufzHriAwZSAmd");
    }

    #[test]
    fn entering_a_scope_with_no_ancestry_stays_on_that_scope() {
        // A DE-native merchant, or one Hyperswitch has not synced. There is no organization to
        // name, and inventing one would let the switcher offer scopes the tree never placed
        // together — so the session stays where it is, as it did before grants existed.
        let grant = view_grant("merchant_385bd763d034", None);
        assert_eq!(grant.level, GrantLevel::Profile);
        assert_eq!(grant.id, "merchant_385bd763d034");
    }

    #[test]
    fn a_scoped_code_round_trips() {
        let original = HandoffCode::Scoped {
            merchant_id: "pro_abc".to_string(),
            grant: ScopeGrant {
                level: GrantLevel::Org,
                id: "org_abc".to_string(),
            },
            perms: Some(vec![auth::Permission::RoutingRead]),
            email: Some("someone@example.com".to_string()),
        };

        let encoded = serde_json::to_string(&original).expect("serializes");
        let decoded: HandoffCode = serde_json::from_str(&encoded).expect("deserializes");
        let (merchant_id, grant, perms, email) = decoded.resolve();

        assert_eq!(merchant_id, "pro_abc");
        assert_eq!(grant.level, GrantLevel::Org);
        assert_eq!(grant.id, "org_abc");
        assert_eq!(perms, Some(vec![auth::Permission::RoutingRead]));
        assert_eq!(email, Some("someone@example.com".to_string()));
    }

    #[test]
    fn switcher_labels_keep_same_named_profiles_apart() {
        // The case an org grant creates: "default" under two different merchants.
        assert_eq!(
            switcher_label(&scope("pro_1", Some("default"), Some("Clothing"))),
            "Clothing / default"
        );
        assert_eq!(
            switcher_label(&scope("pro_2", Some("default"), Some("Grocery"))),
            "Grocery / default"
        );
    }

    #[test]
    fn switcher_labels_fall_back_to_the_scope_id() {
        // An unsynced or partly-synced scope must still render as a selectable row.
        assert_eq!(switcher_label(&scope("pro_3", None, None)), "pro_3");
        assert_eq!(
            switcher_label(&scope("pro_4", None, Some("Clothing"))),
            "Clothing / pro_4"
        );
        assert_eq!(
            switcher_label(&scope("pro_5", Some("default"), None)),
            "default"
        );
    }
}
