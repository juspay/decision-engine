use crate::{
    decider::gatewaydecider::runner::ResponseBody, error::ApiClientError, storage::consts,
};
use axum::{body::Body, extract::Request};
use error_stack::ResultExt;
use hyper::{StatusCode, Uri};
use rand::Rng;
use reqwest::{
    header::{HeaderMap, HeaderValue, CONTENT_TYPE},
    Client,
};
use serde::Deserialize;

use std::time::{SystemTime, UNIX_EPOCH};
/// Date-time utilities.
pub mod date_time {
    use serde::{Deserialize, Deserializer};
    use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time};

    /// Create a new [`PrimitiveDateTime`] with the current date and time in UTC.
    pub fn now() -> PrimitiveDateTime {
        let utc_date_time = OffsetDateTime::now_utc();
        PrimitiveDateTime::new(utc_date_time.date(), utc_date_time.time())
    }

    /// An optional `YYYY-MM-DDTHH:MM:SS` field. Each part is read as a plain number, so unpadded
    /// parts and a short year are accepted. Any other text is a deserialization error.
    pub fn deserialize_optional_datetime<'de, D>(
        deserializer: D,
    ) -> Result<Option<PrimitiveDateTime>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<String>::deserialize(deserializer)?
            .map(|text| parse_numeric_parts(&text).map_err(serde::de::Error::custom))
            .transpose()
    }

    /// An optional `YYYY-MM-DDTHH:MM:SS` field, zero-padded. Text in any other form reads as absent.
    pub fn deserialize_optional_datetime_or_none<'de, D>(
        deserializer: D,
    ) -> Result<Option<PrimitiveDateTime>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let format =
            time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
        Ok(Option::<String>::deserialize(deserializer)?
            .and_then(|text| PrimitiveDateTime::parse(&text, &format).ok()))
    }

    fn parse_numeric_parts(text: &str) -> Result<PrimitiveDateTime, String> {
        let parts: Vec<&str> = text.split('T').collect();
        let [date, time] = parts[..] else {
            return Err("Invalid datetime format".to_string());
        };
        let date_parts: Vec<&str> = date.split('-').collect();
        let [year, month, day] = date_parts[..] else {
            return Err("Invalid date format".to_string());
        };
        let year: i32 = year.parse().map_err(|e| format!("{e}"))?;
        let month: u8 = month.parse().map_err(|e| format!("{e}"))?;
        let month = Month::try_from(month).map_err(|_| "Invalid month".to_string())?;
        let day: u8 = day.parse().map_err(|e| format!("{e}"))?;

        let time_parts: Vec<&str> = time.split(':').collect();
        let [hour, minute, second] = time_parts[..] else {
            return Err("Invalid time format".to_string());
        };
        let hour: u8 = hour.parse().map_err(|e| format!("{e}"))?;
        let minute: u8 = minute.parse().map_err(|e| format!("{e}"))?;
        let second: u8 = second.parse().map_err(|e| format!("{e}"))?;

        let date = Date::from_calendar_date(year, month, day).map_err(|e| format!("{e}"))?;
        let time = Time::from_hms(hour, minute, second).map_err(|e| format!("{e}"))?;
        Ok(PrimitiveDateTime::new(date, time))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use time::macros::datetime;

        #[derive(serde::Deserialize)]
        struct Strict {
            #[serde(deserialize_with = "deserialize_optional_datetime")]
            v: Option<PrimitiveDateTime>,
        }

        #[derive(serde::Deserialize)]
        struct OrNone {
            #[serde(deserialize_with = "deserialize_optional_datetime_or_none")]
            v: Option<PrimitiveDateTime>,
        }

        fn strict(json: &str) -> Result<Option<PrimitiveDateTime>, String> {
            serde_json::from_str::<Strict>(&format!("{{\"v\":{json}}}"))
                .map(|row| row.v)
                .map_err(|e| e.to_string())
        }

        fn or_none(json: &str) -> Option<PrimitiveDateTime> {
            serde_json::from_str::<OrNone>(&format!("{{\"v\":{json}}}"))
                .map(|row| row.v)
                .expect("a string or null always deserializes")
        }

        #[test]
        fn both_read_a_padded_value_and_null() {
            let expected = datetime!(2024-03-05 07:08:09);
            assert_eq!(strict(r#""2024-03-05T07:08:09""#), Ok(Some(expected)));
            assert_eq!(or_none(r#""2024-03-05T07:08:09""#), Some(expected));
            assert_eq!(strict(r#""+2024-03-05T07:08:09""#), Ok(Some(expected)));
            assert_eq!(or_none(r#""+2024-03-05T07:08:09""#), Some(expected));
            assert_eq!(strict("null"), Ok(None));
            assert_eq!(or_none("null"), None);
        }

        #[test]
        fn only_the_strict_form_reads_unpadded_parts() {
            assert_eq!(
                strict(r#""2024-3-5T7:8:9""#),
                Ok(Some(datetime!(2024-03-05 07:08:09)))
            );
            assert_eq!(
                strict(r#""24-03-05T07:08:09""#),
                Ok(Some(datetime!(0024-03-05 07:08:09)))
            );
            assert_eq!(or_none(r#""2024-3-5T7:8:9""#), None);
            assert_eq!(or_none(r#""24-03-05T07:08:09""#), None);
        }

        #[test]
        fn other_text_is_an_error_or_absent() {
            for text in [
                r#""2024-03-05T07:08:09.5""#,
                r#""2024-03-05T07:08:09Z""#,
                r#""2024-03-05 07:08:09""#,
                r#""garbage""#,
                r#""""#,
                r#""2024-13-01T00:00:00""#,
                r#""2024-02-30T00:00:00""#,
                r#"" 2024-03-05T07:08:09""#,
                r#""2024-03-05T07:08""#,
            ] {
                assert!(strict(text).is_err(), "{text} should be refused");
                assert_eq!(or_none(text), None, "{text} should read as absent");
            }
        }

        #[test]
        fn the_strict_form_names_what_is_wrong() {
            for (text, message) in [
                (r#""garbage""#, "Invalid datetime format"),
                (r#""2024-03T07:08:09""#, "Invalid date format"),
                (r#""2024-13-01T00:00:00""#, "Invalid month"),
                (r#""2024-03-05T07:08""#, "Invalid time format"),
            ] {
                let error = strict(text).expect_err(text);
                assert!(error.starts_with(message), "{text}: {error}");
            }
        }
    }
}

pub fn record_fields_from_header(request: &Request<Body>) -> tracing::Span {
    let span = tracing::info_span!(
        "request",
        method = %request.method(),
        uri = %request.uri(),
        version = ?request.version(),
        "x-request-id" = tracing::field::Empty,
        "x-global-request-id" = tracing::field::Empty,
        merchant_id = tracing::field::Empty,
        payment_id = tracing::field::Empty,
        tenant_id = tracing::field::Empty,
        schema_version = tracing::field::Empty,
    );

    let headers = request.headers();

    let record_field = |key: &str, field_name: &str| {
        if let Some(val) = headers.get(key).and_then(|v| v.to_str().ok()) {
            span.record(field_name, val);
        }
    };

    record_field(consts::X_TENANT_ID, "tenant_id");
    record_field("x-merchant-id", "merchant_id");
    record_field(consts::X_REQUEST_ID, "x-request-id");
    record_field(consts::X_GLOBAL_REQUEST_ID, "x-global-request-id");
    span.record("schema_version", "V2");

    span
}

/// Effectively, equivalent to `Result<T, error_stack::Report<E>>`
pub type CustomResult<T, E> = error_stack::Result<T, E>;

/// Parsing Errors
#[allow(missing_docs)] // Only to prevent warnings about struct fields not being documented
#[derive(Debug, thiserror::Error)]
pub enum ParsingError {
    ///Failed to parse enum
    #[error("Failed to parse enum: {0}")]
    EnumParseFailure(&'static str),
    ///Failed to parse struct
    #[error("Failed to parse struct: {0}")]
    StructParseFailure(&'static str),
    /// Failed to encode data to given format
    #[error("Failed to serialize to {0} format")]
    EncodeError(&'static str),
    /// Failed to parse data
    #[error("Unknown error while parsing")]
    UnknownError,
    /// Failed to parse datetime
    #[error("Failed to parse datetime")]
    DateTimeParsingError,
    /// Failed to parse email
    #[error("Failed to parse email")]
    EmailParsingError,
    /// Failed to parse phone number
    #[error("Failed to parse phone number")]
    PhoneNumberParsingError,
    /// Failed to parse Float value for converting to decimal points
    #[error("Failed to parse Float value for converting to decimal points")]
    FloatToDecimalConversionFailure,
    /// Failed to parse Decimal value for i64 value conversion
    #[error("Failed to parse Decimal value for i64 value conversion")]
    DecimalToI64ConversionFailure,
    /// Failed to parse string value for f64 value conversion
    #[error("Failed to parse string value for f64 value conversion")]
    StringToFloatConversionFailure,
    /// Failed to parse i64 value for f64 value conversion
    #[error("Failed to parse i64 value for f64 value conversion")]
    I64ToDecimalConversionFailure,
    /// Failed to parse String value to Decimal value conversion because `error`
    #[error("Failed to parse String value to Decimal value conversion because {error}")]
    StringToDecimalConversionFailure { error: String },
    /// Failed to convert the given integer because of integer overflow error
    #[error("Integer Overflow error")]
    IntegerOverflow,
}

/// Extending functionalities of `String` for performing parsing
pub trait StringExt<T> {
    /// Convert `String` into type `<T>` (which being an `enum`)
    fn parse_enum(self, enum_name: &'static str) -> CustomResult<T, ParsingError>
    where
        T: std::str::FromStr,
        // Requirement for converting the `Err` variant of `FromStr` to `Report<Err>`
        <T as std::str::FromStr>::Err: std::error::Error + Send + Sync + 'static;

    /// Convert `serde_json::Value` into type `<T>` by using `serde::Deserialize`
    fn parse_struct<'de>(&'de self, type_name: &'static str) -> CustomResult<T, ParsingError>
    where
        T: Deserialize<'de>;
}

impl<T> StringExt<T> for String {
    fn parse_enum(self, enum_name: &'static str) -> CustomResult<T, ParsingError>
    where
        T: std::str::FromStr,
        <T as std::str::FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        T::from_str(&self)
            .change_context(ParsingError::EnumParseFailure(enum_name))
            .attach_printable_lazy(|| format!("Invalid enum variant {self:?} for enum {enum_name}"))
    }

    fn parse_struct<'de>(&'de self, type_name: &'static str) -> CustomResult<T, ParsingError>
    where
        T: Deserialize<'de>,
    {
        serde_json::from_str::<T>(self)
            .change_context(ParsingError::StructParseFailure(type_name))
            .attach_printable_lazy(|| format!("Unable to parse {type_name} from string {:?}", self))
    }
}

/// POST `body` as JSON to `url`. `extra_headers` are sent as well but kept out of the debug log, so
/// they may carry credentials.
pub async fn call_api(
    url: &str,
    body: &serde_json::Value,
    extra_headers: HeaderMap,
) -> Result<ResponseBody, ApiClientError> {
    let client = Client::new();
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    crate::logger::debug!("Calling API: {}", url);
    crate::logger::debug!("Request Body: {}", body);
    crate::logger::debug!("Headers: {:?}", headers);
    headers.extend(extra_headers);

    // Validate URL
    if url.parse::<Uri>().is_err() {
        crate::logger::error!("Invalid URL: {}", url);
        return Err(ApiClientError::RequestNotSent);
    }

    // Serialize the body
    let body = serde_json::to_string(body).map_err(|err| {
        crate::logger::error!("Error serializing body: {}", err);
        ApiClientError::RequestNotSent
    })?;

    // Send the request
    let response = client
        .post(url)
        .headers(headers)
        .body(body.to_string())
        .send()
        .await
        .map_err(|err| {
            crate::logger::error!("Error sending request: {}", err);
            ApiClientError::RequestNotSent
        })?;

    let status_code = response.status();

    // Parse the response body
    let body_bytes = response
        .bytes()
        .await
        .map_err(|_| ApiClientError::ResponseDecodingFailed)?;

    if status_code.is_success() {
        // Deserialize the response body into `ResponseBody`
        let body: ResponseBody = serde_json::from_slice(&body_bytes)
            .map_err(|_| ApiClientError::ResponseDecodingFailed)?;
        Ok(body)
    } else {
        // Map errors based on the status code
        match status_code {
            StatusCode::BAD_REQUEST => Err(ApiClientError::BadRequest(body_bytes)),
            StatusCode::UNAUTHORIZED => Err(ApiClientError::Unauthorized(body_bytes)),
            StatusCode::INTERNAL_SERVER_ERROR => {
                Err(ApiClientError::InternalServerError(body_bytes))
            }
            _ => Err(ApiClientError::Unexpected {
                status_code,
                message: body_bytes,
            }),
        }
    }
}

pub fn generate_random_number(_tag: String, range: (f64, f64)) -> f64 {
    let (min, max) = range;

    // Create a random number generator
    let mut rng = rand::thread_rng();

    // Handle invalid range
    if min > max {
        return rng.gen_range(max..=min);
    }
    rng.gen_range(min..=max)
    // Generate a random number in the range (inclusive)
}

pub fn get_current_date_in_millis() -> u128 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("Time went backwards");

    since_epoch.as_millis()
}
