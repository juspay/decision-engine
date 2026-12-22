use std::future::Future;
use std::pin::Pin;

use error_stack::Result;
use error_stack::ResultExt;
use fred::types::SetOptions;
use fred::{
    clients::Transaction,
    interfaces::{
        HashesInterface, HyperloglogInterface, KeysInterface, ListInterface, SetsInterface,
        SortedSetsInterface, TransactionInterface,
    },
    types::{Expiration, FromRedis},
};
use redis_interface::{errors, types::DelReply, RedisConnectionPool, RedisConnectionWithContext};
use std::fmt::Debug;
use std::str;
use std::sync::Arc;
use std::time::Duration;

use crate::config::CompressionFilepath;
#[cfg(feature = "redis_compression")]
use crate::logger;
#[cfg(feature = "redis_compression")]
use crate::redis::feature::{
    RedisCompressionConfig, RedisCompressionConfigCombined, RedisDataStruct,
};
#[cfg(not(feature = "redis_compression"))]
use crate::redis::feature::{RedisCompressionConfigCombined, RedisDataStruct};
#[cfg(feature = "redis_compression")]
use fred::types::RedisValue;
#[cfg(feature = "redis_compression")]
use serde::de::DeserializeOwned;
#[cfg(feature = "redis_compression")]
use std::env;
#[cfg(feature = "redis_compression")]
use std::fs::File;
#[cfg(feature = "redis_compression")]
use std::io::{Cursor, Read};
#[cfg(feature = "redis_compression")]
use zstd::bulk::Compressor;
#[cfg(feature = "redis_compression")]
use zstd::stream::read::Decoder;

pub struct RedisConnectionWrapper {
    pub conn: Arc<RedisConnectionPool>,
    pub compression_file_path: Option<CompressionFilepath>,
}

#[allow(dead_code)]
const ZSTD_MAGIC_BYTES: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD];

impl RedisConnectionWrapper {
    pub fn new(
        redis_conn: RedisConnectionPool,
        compression_file_path: Option<CompressionFilepath>,
        command_timeout: Duration,
    ) -> Self {
        use fred::interfaces::ClientLike;
        // fred's own per-command timeout, for the pool and the pub/sub clients beside it.
        // `redis_interface` only takes whole seconds, at least `unresponsive_timeout`, so it is
        // set here instead.
        fn set_command_timeout(client: &impl ClientLike, command_timeout: Duration) {
            let mut perf = client.perf_config();
            perf.default_command_timeout = command_timeout;
            client.update_perf_config(perf);
        }
        set_command_timeout(&*redis_conn.pool, command_timeout);
        set_command_timeout(&**redis_conn.publisher, command_timeout);
        set_command_timeout(&**redis_conn.subscriber, command_timeout);
        Self {
            conn: Arc::new(redis_conn),
            compression_file_path,
        }
    }

    /// Handle for the `redis_interface` command helpers, which take the connection
    /// through a request-scoped wrapper.
    pub fn commands(&self) -> RedisConnectionWithContext {
        RedisConnectionWithContext::new_without_context(Arc::clone(&self.conn))
    }

    #[cfg(feature = "redis_compression")]
    fn compress_string_with_config(
        &self,
        value: &str,
        key: &str,
        redis_compression_config: Option<&RedisCompressionConfigCombined>,
        redis_type: RedisDataStruct,
    ) -> Vec<u8> {
        logger::debug!(
            "REDIS_ZSTD_COMPRESS - compress_string_with_config called with key: {}, value length: {}",
            key,
            value.len()
        );

        let json = value.as_bytes().to_vec();

        let redis_compression_eligible_length = env::var("REDIS_COMPRESSION_ELIGIBLE_LENGTH")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(200);

        let redis_type_key = redis_type.as_str();

        logger::debug!(
            "REDIS_ZSTD_COMPRESS - Redis Type Key: {}, JSON Length: {}, redis_compression_config: {:?}, key: {} , eligible_length: {}",
            redis_type_key,
            json.len(),
            redis_compression_config,
            key,
            redis_compression_eligible_length
        );

        let final_value = match redis_compression_config {
            Some(config_combined) if config_combined.isRedisCompEnabled => {
                match config_combined
                    .redisCompressionConfig
                    .as_ref()
                    .and_then(|config| config.get(redis_type_key))
                {
                    Some(comp_conf)
                        if json.len() > redis_compression_eligible_length
                            && comp_conf.compEnabled =>
                    {
                        logger::debug!(
                            "REDIS_ZSTD_COMPRESS - Compressing data for key: {}, dictId: {}",
                            key,
                            comp_conf.dictId
                        );
                        self.compress_with_dict(&json, comp_conf, key)
                    }
                    _ => {
                        logger::debug!(
                            "REDIS_ZSTD_COMPRESS - Skipping compression for key: {} (length or compEnabled check failed)",
                            key
                        );
                        json
                    }
                }
            }
            _ => {
                logger::debug!(
                    "REDIS_ZSTD_COMPRESS - Skipping compression for key: {} (redis compression not enabled or config not present)",
                    key
                );
                json
            }
        };

        logger::debug!(
            "REDIS_ZSTD_COMPRESS - Compressed/processed key: {}, final value length: {}, is_compressed: {}",
            key,
            final_value.len(),
            Self::is_zstd_compressed(&final_value)
        );

        final_value
    }

    #[cfg(feature = "redis_compression")]
    fn compress_with_dict(
        &self,
        json: &[u8],
        comp_conf: &RedisCompressionConfig,
        key: &str,
    ) -> Vec<u8> {
        let dict_file_path = match &self.compression_file_path {
            Some(compression_config) => format!(
                "{}/{}.dict",
                compression_config.zstd_compression_filepath, comp_conf.dictId
            ),
            None => {
                logger::debug!(
                    "REDIS_ZSTD_COMPRESS - Compression filepath not configured for key: {}",
                    key
                );
                return json.to_vec();
            }
        };

        match std::fs::read(&dict_file_path) {
            Ok(dict_bytes) => {
                let compression_level = comp_conf
                    .compLevel
                    .as_ref()
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(3);

                match Compressor::with_dictionary(compression_level, &dict_bytes) {
                    Ok(mut compressor) => match compressor.compress(json) {
                        Ok(compressed) => {
                            logger::debug!(
                                    "REDIS_ZSTD_COMPRESS - Successfully compressed data for key: {}, original length: {}, compressed length: {}",
                                    key,
                                    json.len(),
                                    compressed.len()
                                );
                            return compressed;
                        }
                        Err(e) => {
                            logger::error!("Compression failed for key {}: {:?}", key, e);
                        }
                    },
                    Err(e) => {
                        logger::error!("Failed to create compressor for key {}: {:?}", key, e);
                    }
                }
            }
            Err(e) => {
                logger::error!(
                    "Failed to read dictionary file {} for key {}: {:?}",
                    dict_file_path,
                    key,
                    e
                );
            }
        }

        json.to_vec()
    }

    #[cfg(not(feature = "redis_compression"))]
    pub async fn set_key<V>(
        &self,
        key: &str,
        value: V,
        _redis_compression_config: Option<RedisCompressionConfigCombined>,
        _redis_type: RedisDataStruct,
    ) -> Result<(), errors::RedisError>
    where
        V: serde::Serialize + Debug,
    {
        self.commands()
            .serialize_and_set_key(&key.into(), value)
            .await
    }

    #[cfg(feature = "redis_compression")]
    pub async fn set_key(
        &self,
        key: &str,
        value: &str,
        redis_compression_config: Option<RedisCompressionConfigCombined>,
        redis_type: RedisDataStruct,
    ) -> Result<(), errors::RedisError> {
        let final_value = self.compress_string_with_config(
            value,
            key,
            redis_compression_config.as_ref(),
            redis_type,
        );

        // Convert Vec<u8> to RedisValue::Bytes for proper serialization
        let redis_value = RedisValue::Bytes(final_value.into());

        self.conn
            .pool
            .set::<(), _, _>(key, redis_value, None, None, false)
            .await
            .change_context(errors::RedisError::SetHashFailed)?;

        logger::debug!(
            "REDIS_ZSTD_COMPRESS - REDIS_COMPRESSION - Successfully set key: {} (string type)",
            key
        );

        Ok(())
    }

    pub async fn set_key_with_ttl<V>(
        &self,
        key: &str,
        value: V,
        ttl: i64,
    ) -> Result<(), errors::RedisError>
    where
        V: serde::Serialize + Debug,
    {
        self.commands()
            .serialize_and_set_key_with_expiry(&key.into(), value, ttl)
            .await
    }

    #[cfg(feature = "redis_compression")]
    fn is_zstd_compressed(data: &[u8]) -> bool {
        data.len() >= 4 && data[..4] == [0x28, 0xB5, 0x2F, 0xFD]
    }
    #[cfg(feature = "redis_compression")]
    fn extract_dict_id_from_cdata(cdata: &[u8]) -> Option<String> {
        // Haskell magic: "(\181/\253"
        let magic_number: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

        if cdata.len() > 9 && cdata[0..4] == magic_number {
            let cdata_wo_magic = &cdata[4..];

            let frame_header_w = cdata_wo_magic[0];

            // getDictionaryLengthFromDictID (bit1, bit0)
            let bit1 = ((frame_header_w >> 1) & 1) == 1;
            let bit0 = (frame_header_w & 1) == 1;

            let dict_id_size = match (bit1, bit0) {
                (false, false) => 1,
                (false, true) => 1,
                (true, false) => 2,
                (true, true) => 4,
            };

            // singleSegmentFlag = bit 5
            let single_segment_flag = ((frame_header_w >> 5) & 1) == 1;

            let start_offset = if single_segment_flag { 1 } else { 2 };

            if cdata_wo_magic.len() < start_offset + dict_id_size {
                return None;
            }

            let dict_id_bytes = &cdata_wo_magic[start_offset..start_offset + dict_id_size];

            // decodeDictId → convert bytes to hex string
            let decoded = Self::decode_dict_id(dict_id_bytes);

            Some(decoded)
        } else {
            None
        }
    }

    #[cfg(feature = "redis_compression")]
    fn decode_dict_id(bytes: &[u8]) -> String {
        let val = match bytes.len() {
            1 => bytes[0] as u32,
            2 => {
                let s8 = bytes[0] as u32;
                let f8 = bytes[1] as u32;
                (f8 << 8) | s8
            }
            3 => {
                let a8 = bytes[0] as u32;
                let b8 = bytes[1] as u32;
                let c8 = bytes[2] as u32;
                (c8 << 16) | (b8 << 8) | a8
            }
            4 => {
                let a8 = bytes[0] as u32;
                let b8 = bytes[1] as u32;
                let c8 = bytes[2] as u32;
                let d8 = bytes[3] as u32;
                ((d8 << 8) | c8) << 16 | (b8 << 8) | a8
            }
            _ => {
                logger::error!("Unexpected dict_id size: {}", bytes.len());
                return "0".to_string();
            }
        };

        val.to_string()
    }

    #[cfg(feature = "redis_compression")]
    pub async fn get_key<T>(
        &self,
        key: &str,
        _type_name: &'static str,
    ) -> Result<T, errors::RedisError>
    where
        T: DeserializeOwned,
    {
        let raw_bytes: Vec<u8> = self.commands().get_key(&key.into()).await?;

        if raw_bytes.is_empty() {
            return Err(errors::RedisError::GetFailed.into());
        }

        self.decode_value(key, &raw_bytes)
    }

    /// Decodes a stored value, decompressing it first when it carries a zstd dictionary id.
    #[cfg(feature = "redis_compression")]
    fn decode_value<T>(&self, key: &str, raw_bytes: &[u8]) -> Result<T, errors::RedisError>
    where
        T: DeserializeOwned,
    {
        match Self::extract_dict_id_from_cdata(raw_bytes) {
            Some(dict_id) => {
                let dict_file_path = match &self.compression_file_path {
                    Some(compression_config) => format!(
                        "{}/{}.dict",
                        compression_config.zstd_compression_filepath, dict_id
                    ),
                    None => {
                        logger::debug!(
                            "REDIS_ZSTD_COMPRESS - Compression filepath not configured for key: {}",
                            key
                        );
                        return serde_json::from_slice(raw_bytes)
                            .change_context(errors::RedisError::GetFailed);
                    }
                };

                let mut dict_file = File::open(&dict_file_path).map_err(|e| {
                    logger::error!(
                        "Failed to open dictionary file {} for key {}: {:?}",
                        dict_file_path,
                        key,
                        e
                    );
                    errors::RedisError::UnknownResult
                })?;

                let mut dict_bytes = Vec::new();
                dict_file.read_to_end(&mut dict_bytes).map_err(|e| {
                    logger::error!("Failed to read dictionary file for key {}: {:?}", key, e);
                    errors::RedisError::GetFailed
                })?;

                let mut decoder = Decoder::with_dictionary(Cursor::new(raw_bytes), &dict_bytes)
                    .map_err(|e| {
                        logger::error!("Failed to create ZSTD decoder for key {}: {:?}", key, e);
                        errors::RedisError::GetFailed
                    })?;

                let mut decompressed = Vec::new();
                decoder.read_to_end(&mut decompressed).map_err(|e| {
                    logger::error!("Failed to decompress data for key {}: {:?}", key, e);
                    errors::RedisError::GetFailed
                })?;

                serde_json::from_slice(&decompressed).change_context(errors::RedisError::GetFailed)
            }
            None => serde_json::from_slice(raw_bytes).change_context(errors::RedisError::GetFailed),
        }
    }

    #[cfg(not(feature = "redis_compression"))]
    pub async fn get_key<T>(
        &self,
        key: &str,
        type_name: &'static str,
    ) -> Result<T, errors::RedisError>
    where
        T: serde::de::DeserializeOwned,
    {
        self.commands()
            .get_and_deserialize_key(&key.into(), type_name)
            .await
    }

    /// Reads a JSON value: `Ok(None)` if absent, `Err(JsonDeserializationFailed)` if it does not
    /// decode, any other `Err` if Redis did not answer. Use it where "Redis down" must not read
    /// as "no data": `get_key` returns `Err` for an absent key.
    pub async fn get_key_opt<T>(&self, key: &str) -> Result<Option<T>, errors::RedisError>
    where
        T: serde::de::DeserializeOwned,
    {
        // A nil reply reads as an empty byte string.
        let raw_bytes: Vec<u8> = self.commands().get_key(&key.into()).await?;
        if raw_bytes.is_empty() {
            return Ok(None);
        }
        self.decode_present_value(key, &raw_bytes).map(Some)
    }

    /// Reads a routing score: `Ok(None)` when absent or undecodable, [`ScoresUnavailable`] when
    /// Redis cannot answer.
    pub async fn get_score<T>(&self, key: &str) -> ScoreRead<Option<T>>
    where
        T: serde::de::DeserializeOwned,
    {
        score_read(key, self.get_key_opt::<T>(key).await)
    }

    /// The first `len` entries of a score window, empty when absent; as [`Self::get_score`].
    pub async fn get_score_window(&self, key: &str, len: i64) -> ScoreRead<Vec<String>> {
        score_read(key, self.get_list_range(key, 0, len - 1).await)
    }

    /// A routing score stored in a hash field; as [`Self::get_score`].
    pub async fn hget_score<T>(&self, key: &str, field: &str) -> ScoreRead<Option<T>>
    where
        T: serde::de::DeserializeOwned,
    {
        score_read(key, self.hget::<T>(key, field, "score").await)
    }

    #[cfg(feature = "redis_compression")]
    fn decode_present_value<T>(&self, key: &str, raw_bytes: &[u8]) -> Result<T, errors::RedisError>
    where
        T: DeserializeOwned,
    {
        self.decode_value(key, raw_bytes)
            .change_context(errors::RedisError::JsonDeserializationFailed)
    }

    #[cfg(not(feature = "redis_compression"))]
    fn decode_present_value<T>(&self, _key: &str, raw_bytes: &[u8]) -> Result<T, errors::RedisError>
    where
        T: serde::de::DeserializeOwned,
    {
        serde_json::from_slice(raw_bytes)
            .change_context(errors::RedisError::JsonDeserializationFailed)
    }

    #[cfg(feature = "redis_compression")]
    pub async fn get_key_string(&self, key: &str) -> Result<String, errors::RedisError> {
        self.get_key::<String>(key, "").await
    }

    #[cfg(not(feature = "redis_compression"))]
    pub async fn get_key_string(&self, key: &str) -> Result<String, errors::RedisError> {
        self.get_key::<String>(key, "").await
    }

    /// Atomically read and delete a string key (`GETDEL`), returning `None` when the key
    /// did not exist. Use this for single-use tokens: a plain `get` followed by a later
    /// `delete` lets two concurrent requests read the same token before either removes it.
    pub async fn get_and_delete_key_string(
        &self,
        key: &str,
    ) -> Result<Option<String>, errors::RedisError> {
        self.get_and_delete_key(key).await
    }

    /// [`Self::get_and_delete_key_string`] for a JSON value written by `set_key_with_ttl`.
    pub async fn get_and_delete_key<T>(&self, key: &str) -> Result<Option<T>, errors::RedisError>
    where
        T: serde::de::DeserializeOwned,
    {
        let value: Vec<u8> = self
            .conn
            .pool
            .getdel(self.conn.add_prefix(key))
            .await
            .change_context(errors::RedisError::GetFailed)?;

        if value.is_empty() {
            return Ok(None);
        }

        serde_json::from_slice(&value)
            .change_context(errors::RedisError::JsonDeserializationFailed)
            .map(Some)
    }

    pub async fn get_list_range(
        &self,
        key: &str,
        start: i64,
        stop: i64,
    ) -> Result<Vec<String>, errors::RedisError> {
        self.conn
            .pool
            .lrange(key, start, stop)
            .await
            .change_context(errors::RedisError::GetListLengthFailed)
    }

    pub async fn delete_key(&self, key: &str) -> Result<DelReply, errors::RedisError> {
        self.conn
            .pool
            .del(key)
            .await
            .change_context(errors::RedisError::DeleteFailed)
    }

    /// Delete every key matching `pattern` (glob, e.g. `prefix_*`) and return how many
    /// were removed. Uses a cursor-based `SCAN` (never `KEYS`, which blocks the server),
    /// run on every primary node in cluster mode, since a single `SCAN` only walks one
    /// node. Deletes each key individually: in cluster mode each SR key carries its own
    /// hash tag, so a single multi-key `DEL` could span slots and fail — one at a time
    /// stays slot-safe. Intended for scoped admin flushes (e.g. clearing one merchant's
    /// gateway scores), not hot-path use.
    pub async fn delete_keys_by_pattern(&self, pattern: &str) -> Result<usize, errors::RedisError> {
        use fred::interfaces::ClientLike;
        use fred::types::Scanner;
        use futures::stream::StreamExt;

        let client = self.conn.pool.next();
        let mut scan_stream = if client.is_clustered() {
            client
                .scan_cluster(pattern.to_string(), Some(100), None)
                .boxed()
        } else {
            client.scan(pattern.to_string(), Some(100), None).boxed()
        };
        let mut deleted = 0usize;

        while let Some(page) = scan_stream.next().await {
            let mut page = page.change_context(errors::RedisError::GetFailed)?;
            if let Some(keys) = page.take_results() {
                for key in keys {
                    let _: i64 = self
                        .conn
                        .pool
                        .del(key)
                        .await
                        .change_context(errors::RedisError::DeleteFailed)?;
                    deleted += 1;
                }
            }
            // Advance the cursor; without this the scan stops after the first page.
            let _ = page.next();
        }

        Ok(deleted)
    }

    pub async fn increment_key(&self, key: &str) -> Result<i64, errors::RedisError> {
        self.conn
            .pool
            .incr(key)
            .await
            .change_context(errors::RedisError::IncrementHashFieldFailed)
    }

    pub async fn decrement_key(&self, key: &str) -> Result<i64, errors::RedisError> {
        self.conn
            .pool
            .decr(key)
            .await
            .change_context(errors::RedisError::IncrementHashFieldFailed)
    }

    /// `PFADD` `member` to each HyperLogLog in `keys` and sets each one's TTL to `ttl` seconds, in
    /// one pipelined round trip.
    pub async fn pfadd_all_with_ttl(
        &self,
        keys: &[String],
        member: &str,
        ttl: i64,
    ) -> Result<(), errors::RedisError> {
        let pipeline = self.conn.pool.next().pipeline();
        for key in keys {
            let _: () = pipeline
                .pfadd(key.as_str(), member)
                .await
                .change_context(errors::RedisError::SetFailed)?;
            let _: () = pipeline
                .expire(key.as_str(), ttl)
                .await
                .change_context(errors::RedisError::SetFailed)?;
        }
        let _: Vec<fred::types::RedisValue> = pipeline
            .all()
            .await
            .change_context(errors::RedisError::SetFailed)?;
        Ok(())
    }

    /// `SADD` `member` to the set at `key` and sets its TTL to `ttl` seconds, in one pipelined
    /// round trip.
    pub async fn sadd_with_ttl(
        &self,
        key: &str,
        member: &str,
        ttl: i64,
    ) -> Result<(), errors::RedisError> {
        let pipeline = self.conn.pool.next().pipeline();
        let _: () = pipeline
            .sadd(key, member)
            .await
            .change_context(errors::RedisError::SetFailed)?;
        let _: () = pipeline
            .expire(key, ttl)
            .await
            .change_context(errors::RedisError::SetFailed)?;
        let _: Vec<fred::types::RedisValue> = pipeline
            .all()
            .await
            .change_context(errors::RedisError::SetFailed)?;
        Ok(())
    }

    /// `ZADD` and `EXPIRE` in one pipelined round trip.
    pub async fn zadd_with_ttl(
        &self,
        key: &str,
        score: i64,
        member: String,
        ttl: i64,
    ) -> Result<(), errors::RedisError> {
        let pipeline = self.conn.pool.next().pipeline();
        let _: () = pipeline
            .zadd(key, None, None, false, false, (score as f64, member))
            .await
            .change_context(errors::RedisError::SetFailed)?;
        let _: () = pipeline
            .expire(key, ttl)
            .await
            .change_context(errors::RedisError::SetFailed)?;
        let _: Vec<fred::types::RedisValue> = pipeline
            .all()
            .await
            .change_context(errors::RedisError::SetFailed)?;
        Ok(())
    }

    /// Members of the sorted set at `key` scored `min` or more, lowest score first.
    pub async fn zrange_from_score(
        &self,
        key: &str,
        min: i64,
    ) -> Result<Vec<String>, errors::RedisError> {
        self.conn
            .pool
            // A float: fred sends integers as index bounds, which BYSCORE rejects.
            .zrangebyscore(key, min as f64, "+inf", false, None)
            .await
            .change_context(errors::RedisError::GetFailed)
    }

    /// Remove every member of the sorted set at `key` scored below `min`.
    pub async fn zrem_below_score(&self, key: &str, min: i64) -> Result<(), errors::RedisError> {
        let _: i64 = self
            .conn
            .pool
            // fred sends "(n" as a lex bound and integers as indexes, so use an inclusive float.
            .zremrangebyscore(key, "-inf", min.saturating_sub(1) as f64)
            .await
            .change_context(errors::RedisError::DeleteFailed)?;
        Ok(())
    }

    /// Whether `member` is in the set at `key`.
    pub async fn sismember(&self, key: &str, member: &str) -> Result<bool, errors::RedisError> {
        self.conn
            .pool
            .sismember(key, member)
            .await
            .change_context(errors::RedisError::GetFailed)
    }

    /// In one pipelined round trip: `PFCOUNT` of each HyperLogLog in `hyperloglogs`, then `SCARD`
    /// of each set in `sets`, each in order and 0 for a key that doesn't exist.
    pub async fn pfcount_and_scard(
        &self,
        hyperloglogs: &[String],
        sets: &[String],
    ) -> Result<(Vec<u64>, Vec<u64>), errors::RedisError> {
        let pipeline = self.conn.pool.next().pipeline();
        for key in hyperloglogs {
            let _: () = pipeline
                .pfcount(key.as_str())
                .await
                .change_context(errors::RedisError::GetFailed)?;
        }
        for key in sets {
            let _: () = pipeline
                .scard(key.as_str())
                .await
                .change_context(errors::RedisError::GetFailed)?;
        }
        let mut counts: Vec<u64> = pipeline
            .all()
            .await
            .change_context(errors::RedisError::GetFailed)?;
        let set_counts = counts.split_off(hyperloglogs.len().min(counts.len()));
        Ok((counts, set_counts))
    }

    pub async fn expire_key(&self, key: &str, ttl: i64) -> Result<(), errors::RedisError> {
        self.conn
            .pool
            .expire(key, ttl)
            .await
            .change_context(errors::RedisError::IncrementHashFieldFailed)
    }

    /// Lowers the key's TTL to `ttl` seconds, leaving a shorter TTL as it is (`EXPIRE … LT`,
    /// Redis 7.0+). Returns whether the TTL changed; a missing key is left alone and returns false.
    pub async fn shorten_expiry(&self, key: &str, ttl: i64) -> Result<bool, errors::RedisError> {
        use fred::interfaces::ClientLike;
        use fred::types::{ClusterHash, CustomCommand};

        let changed: i64 = self
            .conn
            .pool
            .next()
            .custom(
                CustomCommand::new_static("EXPIRE", ClusterHash::FirstKey, false),
                vec![key.to_string(), ttl.to_string(), "LT".to_string()],
            )
            .await
            .change_context(errors::RedisError::SetExpiryFailed)?;
        Ok(changed == 1)
    }

    #[cfg(not(feature = "redis_compression"))]
    pub async fn setXWithOption(
        &self,
        key: &str,
        value: &str,
        ttl: i64,
        option: SetOptions,
        _redis_compression_config: Option<RedisCompressionConfigCombined>,
        _redis_type: RedisDataStruct,
    ) -> Result<bool, errors::RedisError> {
        self.conn
            .pool
            .set(key, value, Some(Expiration::EX(ttl)), Some(option), false)
            .await
            .change_context(errors::RedisError::SetHashFailed)
    }
    #[cfg(feature = "redis_compression")]
    pub async fn setXWithOption(
        &self,
        key: &str,
        value: &str,
        ttl: i64,
        option: SetOptions,
        redis_compression_config: Option<RedisCompressionConfigCombined>,
        redis_type: RedisDataStruct,
    ) -> Result<bool, errors::RedisError> {
        let final_value = self.compress_string_with_config(
            value,
            key,
            redis_compression_config.as_ref(),
            redis_type,
        );

        // Convert Vec<u8> to RedisValue::Bytes for proper serialization
        let redis_value = RedisValue::Bytes(final_value.into());

        let result = self
            .conn
            .pool
            .set(
                key,
                redis_value,
                Some(Expiration::EX(ttl)),
                Some(option),
                false,
            )
            .await
            .change_context(errors::RedisError::SetHashFailed)?;

        logger::debug!(
            "REDIS_ZSTD_COMPRESS - REDIS_COMPRESSION - Successfully set key: {}, result: {}",
            key,
            result
        );

        Ok(result)
    }
    /// `EXISTS` on a key read through `get_key`, which applies the connection's key prefix.
    pub async fn key_exists(&self, key: &str) -> Result<bool, errors::RedisError> {
        self.commands().exists::<String>(&key.into()).await
    }

    pub async fn exists(&self, key: &str) -> Result<bool, errors::RedisError> {
        self.conn
            .pool
            .exists(key)
            .await
            .change_context(errors::RedisError::GetFailed)
    }

    /// SET key value EX ttl NX — returns true if the key was set, false if it already existed.
    ///
    /// Uses Option<bool> internally because fred maps a Redis nil response (key already exists)
    /// to Ok(None) for Option types, while bool would produce a parse error on nil.
    pub async fn set_key_if_not_exists(
        &self,
        key: &str,
        value: &str,
        ttl: i64,
    ) -> Result<bool, errors::RedisError> {
        let result: Option<bool> = self
            .conn
            .pool
            .set(
                key,
                value,
                Some(Expiration::EX(ttl)),
                Some(SetOptions::NX),
                false,
            )
            .await
            .change_context(errors::RedisError::SetHashFailed)?;
        Ok(result.unwrap_or(false))
    }
    #[cfg(not(feature = "redis_compression"))]
    pub async fn setx(
        &self,
        key: &str,
        value: &str,
        ttl: i64,
        _redis_compression_config: Option<RedisCompressionConfigCombined>,
        _redis_type: RedisDataStruct,
    ) -> Result<(), errors::RedisError> {
        self.conn
            .pool
            .set(key, value, Some(Expiration::EX(ttl)), None, false)
            .await
            .change_context(errors::RedisError::SetHashFailed)
    }
    #[cfg(feature = "redis_compression")]
    pub async fn setx(
        &self,
        key: &str,
        value: &str,
        ttl: i64,
        redis_compression_config: Option<RedisCompressionConfigCombined>,
        redis_type: RedisDataStruct,
    ) -> Result<(), errors::RedisError> {
        let final_value = self.compress_string_with_config(
            value,
            key,
            redis_compression_config.as_ref(),
            redis_type,
        );

        // Convert Vec<u8> to RedisValue::Bytes for proper serialization
        let redis_value = RedisValue::Bytes(final_value.into());

        self.conn
            .pool
            .set::<(), _, _>(key, redis_value, Some(Expiration::EX(ttl)), None, false)
            .await
            .change_context(errors::RedisError::SetHashFailed)?;

        logger::debug!(
            "REDIS_ZSTD_COMPRESS - REDIS_COMPRESSION - Successfully set key: {}",
            key
        );

        Ok(())
    }
    pub async fn multi<R, F>(&self, abort_on_error: bool, f: F) -> Result<R, errors::RedisError>
    where
        R: FromRedis,
        F: for<'a> FnOnce(
            &'a Transaction,
        ) -> Pin<
            Box<dyn Future<Output = Result<(), fred::error::RedisError>> + Send + 'a>,
        >,
    {
        let trx = self.conn.pool.next().multi();
        f(&trx)
            .await
            .change_context(errors::RedisError::UnknownResult)?;
        trx.exec::<R>(abort_on_error)
            .await
            .change_context(errors::RedisError::UnknownResult)
    }

    // Redis Hash Operations
    pub async fn hget<T>(
        &self,
        key: &str,
        field: &str,
        _type_name: &'static str,
    ) -> Result<Option<T>, errors::RedisError>
    where
        T: serde::de::DeserializeOwned,
    {
        let result: Option<String> = self
            .conn
            .pool
            .hget(key, field)
            .await
            .change_context(errors::RedisError::GetFailed)?;

        match result {
            Some(value_str) => {
                let value: T = serde_json::from_str(&value_str)
                    .change_context(errors::RedisError::JsonDeserializationFailed)?;
                Ok(Some(value))
            }
            None => Ok(None),
        }
    }

    // TTL + HINCRBY + EXPIRE in one MULTI: the pre-write TTL (-2 = key absent) gives the
    // caller an atomic new-key signal with zero extra round trips, and a new hash can never
    // be left without a TTL.
    pub async fn hincrby_with_expire(
        &self,
        key: &str,
        field: &str,
        increment: i64,
        ttl_seconds: i64,
    ) -> Result<(i64, i64), errors::RedisError> {
        let key_owned = key.to_string();
        let field_owned = field.to_string();
        let result: Vec<i64> = self
            .multi(false, |transaction| {
                Box::pin(async move {
                    transaction.ttl::<(), _>(&key_owned).await?;
                    transaction
                        .hincrby::<(), _, _>(
                            &RedisKey::from(key_owned.clone()),
                            field_owned.as_str(),
                            increment,
                        )
                        .await?;
                    transaction.expire::<(), _>(&key_owned, ttl_seconds).await?;
                    Ok(())
                })
            })
            .await
            .change_context(errors::RedisError::SetHashFailed)?;
        match (result.first(), result.get(1)) {
            (Some(prev_ttl), Some(new_count)) => Ok((*prev_ttl, *new_count)),
            _ => Err(error_stack::Report::new(errors::RedisError::UnknownResult)),
        }
    }

    pub async fn hlen(&self, key: &str) -> Result<i64, errors::RedisError> {
        self.conn
            .pool
            .hlen(key)
            .await
            .change_context(errors::RedisError::GetFailed)
    }

    // Plain HINCRBY — no TTL re-arm; the caller owns key-lifetime semantics.
    pub async fn hincrby(
        &self,
        key: &str,
        field: &str,
        increment: i64,
    ) -> Result<i64, errors::RedisError> {
        self.conn
            .pool
            .hincrby(key, field, increment)
            .await
            .change_context(errors::RedisError::SetHashFailed)
    }

    pub async fn hgetall_map(
        &self,
        key: &str,
    ) -> Result<std::collections::HashMap<String, String>, errors::RedisError> {
        self.conn
            .pool
            .hgetall(key)
            .await
            .change_context(errors::RedisError::GetFailed)
    }

    pub async fn hdel_field(&self, key: &str, field: &str) -> Result<i64, errors::RedisError> {
        self.conn
            .pool
            .hdel(key, field)
            .await
            .change_context(errors::RedisError::DeleteFailed)
    }
}

/// Redis could not return a routing score (an error or a timeout), so the scores a decision
/// would use are unknown. The cause is logged where the read failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoresUnavailable;

/// The result of a routing score read.
pub type ScoreRead<T> = std::result::Result<T, ScoresUnavailable>;

/// A score read's result. A value that does not decode reads as absent (`T::default()`).
fn score_read<T: Default>(key: &str, read: Result<T, errors::RedisError>) -> ScoreRead<T> {
    match read {
        Ok(value) => Ok(value),
        Err(err)
            if matches!(
                err.current_context(),
                errors::RedisError::JsonDeserializationFailed
            ) =>
        {
            crate::logger::warn!(
                tag = "redis_score_undecodable",
                "Score at {} does not decode: {:?}",
                key,
                err
            );
            Ok(T::default())
        }
        Err(err) => {
            crate::logger::error!(
                tag = "redis_score_unavailable",
                "Score read failed for {}: {:?}",
                key,
                err
            );
            Err(ScoresUnavailable)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_score_read_is_an_error() {
        let read = |result: Result<Option<u8>, errors::RedisError>| score_read("k", result);
        let undecodable = Err(error_stack::report!(
            errors::RedisError::JsonDeserializationFailed
        ));
        let failed = Err(error_stack::report!(errors::RedisError::GetFailed));

        assert_eq!(read(Ok(Some(7))), Ok(Some(7)));
        assert_eq!(read(Ok(None)), Ok(None));
        assert_eq!(read(undecodable), Ok(None));
        assert_eq!(read(failed), Err(ScoresUnavailable));
    }

    /// Run with `REDIS_CLUSTER_URLS=127.0.0.1:7000,127.0.0.1:7001,127.0.0.1:7002`.
    #[tokio::test]
    #[ignore = "requires a Redis cluster at REDIS_CLUSTER_URLS"]
    #[allow(clippy::panic_in_result_fn)]
    async fn delete_keys_by_pattern_covers_every_cluster_node() -> std::result::Result<(), String> {
        let urls = std::env::var("REDIS_CLUSTER_URLS")
            .map_err(|_| "set REDIS_CLUSTER_URLS".to_string())?;
        let mut nodes = urls.split(',');
        let (host, port) = nodes
            .next()
            .and_then(|seed| seed.split_once(':'))
            .ok_or("REDIS_CLUSTER_URLS needs host:port entries")?;
        let settings = redis_interface::RedisSettings {
            host: host.to_string(),
            port: port.parse().map_err(|_| "bad port in REDIS_CLUSTER_URLS")?,
            cluster_enabled: true,
            cluster_urls: nodes.map(|node| format!("node={node}")).collect(),
            ..Default::default()
        };
        let pool = RedisConnectionPool::new_without_event_emitter(&settings)
            .await
            .map_err(|error| error.to_string())?;
        let redis = RedisConnectionWrapper::new(pool, None, std::time::Duration::from_millis(300));

        // SR keys carry their dimensions inside the hash tag, so one merchant's keys sit in
        // different hash slots, and so on different nodes.
        let merchant = format!("reset_test_{}", uuid::Uuid::new_v4().simple());
        let other_merchant = format!("reset_test_{}", uuid::Uuid::new_v4().simple());
        let key = |merchant: &str, i: usize| {
            format!("{{gw_sr_v3_score_{merchant}_ORDER_PAYMENT_CREDIT_CARD_dim{i}_}}score")
        };
        let count = 60;
        for i in 0..count {
            redis
                .conn
                .pool
                .set::<(), _, _>(key(&merchant, i), "1", None, None, false)
                .await
                .map_err(|error| error.to_string())?;
        }
        redis
            .conn
            .pool
            .set::<(), _, _>(key(&other_merchant, 0), "1", None, None, false)
            .await
            .map_err(|error| error.to_string())?;

        let deleted = redis
            .delete_keys_by_pattern(&format!("{{gw_sr_v3_score_{merchant}_*"))
            .await
            .map_err(|error| format!("{error:?}"))?;

        assert_eq!(deleted, count);
        for i in 0..count {
            assert!(!redis
                .exists(&key(&merchant, i))
                .await
                .map_err(|e| format!("{e:?}"))?);
        }
        // Another merchant's scores are kept.
        assert!(redis
            .exists(&key(&other_merchant, 0))
            .await
            .map_err(|e| format!("{e:?}"))?);
        redis
            .delete_key(&key(&other_merchant, 0))
            .await
            .map_err(|error| format!("{error:?}"))?;
        Ok(())
    }

    /// Missing, undecodable and unanswered reads stay distinct. Starts a local `redis-server`.
    #[tokio::test]
    #[ignore = "starts and stops a local redis-server"]
    #[allow(clippy::panic_in_result_fn)]
    async fn get_key_opt_tells_missing_from_unanswered() -> std::result::Result<(), String> {
        let port = 6392;
        let mut server = crate::redis::test_support::start_redis(port)?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let settings = redis_interface::RedisSettings {
            host: "127.0.0.1".to_string(),
            port,
            reconnect_max_attempts: 0,
            reconnect_delay: 500,
            ..Default::default()
        };
        let pool = RedisConnectionPool::new_without_event_emitter(&settings)
            .await
            .map_err(|error| error.to_string())?;
        let redis = RedisConnectionWrapper::new(pool, None, std::time::Duration::from_millis(300));
        let set_raw = |key: &str, value: &'static str| {
            redis
                .conn
                .pool
                .set::<(), _, _>(redis.conn.add_prefix(key), value, None, None, false)
        };

        let missing = redis
            .get_key_opt::<i32>("get_key_opt_missing")
            .await
            .map_err(|error| format!("{error:?}"))?;
        assert_eq!(missing, None);

        set_raw("get_key_opt_present", "7")
            .await
            .map_err(|error| error.to_string())?;
        let present = redis
            .get_key_opt::<i32>("get_key_opt_present")
            .await
            .map_err(|error| format!("{error:?}"))?;
        assert_eq!(present, Some(7));

        set_raw("get_key_opt_corrupt", "{not json")
            .await
            .map_err(|error| error.to_string())?;
        let corrupt = redis.get_key_opt::<i32>("get_key_opt_corrupt").await;
        assert!(matches!(
            corrupt.as_ref().map_err(|error| error.current_context()),
            Err(errors::RedisError::JsonDeserializationFailed)
        ));

        server.kill().map_err(|error| error.to_string())?;
        let _ = server.wait();
        // fred's command timeout bounds the read; it must fail, not read as absent or corrupt.
        let unanswered = redis.get_key_opt::<i32>("get_key_opt_missing").await;
        assert!(
            matches!(
                unanswered.as_ref().map_err(|error| error.current_context()),
                Err(context) if !matches!(context, errors::RedisError::JsonDeserializationFailed)
            ),
            "a server that is gone read as data: {unanswered:?}"
        );
        Ok(())
    }
}
