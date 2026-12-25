//! The `INCOMING_API` access log line the legacy `/decision_gateway` and `/update-score` routes
//! write once per request, with its timings and the request it answers.

use std::time::Instant;

use crate::decider::gatewaydecider::types::ErrorResponse;
use crate::logger;

/// The clock behind a log line's `request_cputime`.
pub(crate) enum CpuClock {
    Wall(Instant),
    Process(cpu_time::ProcessTime),
}

impl CpuClock {
    fn elapsed_ms(&self) -> u64 {
        match self {
            Self::Wall(start) => start.elapsed().as_millis() as u64,
            Self::Process(start) => start.elapsed().as_millis() as u64,
        }
    }
}

pub(crate) struct IncomingApiLog<'a> {
    url: String,
    query_params: String,
    request_time: String,
    x_request_id: &'a str,
    req_headers: String,
    started: Instant,
    cpu: CpuClock,
}

impl<'a> IncomingApiLog<'a> {
    pub(crate) fn start(
        uri: &axum::http::Uri,
        headers: &axum::http::HeaderMap,
        x_request_id: &'a str,
        cpu: CpuClock,
    ) -> Self {
        let url = uri.to_string();
        let query_params = url.split_once('?').map(|x| x.1).unwrap_or("").to_string();
        Self {
            query_params,
            url,
            request_time: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_else(|_| "unknown".to_string()),
            x_request_id,
            req_headers: format!("{:?}", masking::Secret::<_>::new(headers)),
            started: Instant::now(),
            cpu,
        }
    }

    pub(crate) fn query_params(&self) -> &str {
        &self.query_params
    }

    /// Milliseconds of `request_cputime` so far.
    pub(crate) fn cpu_ms(&self) -> u64 {
        self.cpu.elapsed_ms()
    }

    /// The request was answered. `res_body` and `res_code` are logged only when given.
    pub(crate) fn success(
        &self,
        req_body: String,
        res_body: Option<String>,
        bytes_allocated: usize,
        message: &str,
    ) {
        logger::info!(
            url = self.url,
            method = "POST",
            error_category = "NONE",
            request_time = self.request_time,
            query_params = self.query_params,
            latency = self.latency_ms().to_string(),
            x_request_id = self.x_request_id,
            request_cputime = self.cpu_ms().to_string(),
            bytes_allocated = bytes_allocated.to_string(),
            env = crate::logger::env::app_env(),
            action = "POST",
            req_body = req_body,
            req_headers = self.req_headers,
            res_code = res_body.as_ref().map(|_| 200),
            res_body = res_body,
            category = "INCOMING_API",
            "{message}"
        );
    }

    /// The request was refused with `error`. `bytes_allocated` is logged only when given.
    pub(crate) fn error(
        &self,
        req_body: String,
        error: &ErrorResponse,
        bytes_allocated: Option<usize>,
        message: &str,
    ) {
        logger::error!(
            url = self.url,
            method = "POST",
            error_category = "API_ERROR",
            request_time = self.request_time,
            query_params = self.query_params,
            latency = self.latency_ms().to_string(),
            x_request_id = self.x_request_id,
            request_cputime = self.cpu_ms().to_string(),
            bytes_allocated = bytes_allocated.map(|bytes| bytes.to_string()),
            env = crate::logger::env::app_env(),
            action = "POST",
            error_code = error.error_code,
            error_message = error.error_message,
            developer_message = error.error_info.developer_message,
            user_message = error.error_info.user_message,
            req_body = req_body,
            req_headers = self.req_headers,
            category = "INCOMING_API",
            "{message}"
        );
    }

    fn latency_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
}
