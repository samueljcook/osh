use super::{
	EnqueueOptions, EnqueueRequestError, JobId, JobTimeout, Serialize, StoredJobTimeout, TaskDef,
};
use primitives_rs::serialization::json;
use primitives_rs::serialization::json::{JsonError, JsonFormat, JsonLimits, SerializeOptions};

use super::state::MAX_PAYLOAD_JSON_NESTING_DEPTH as MAX_PAYLOAD_JSON_CONTAINER_DEPTH;

/// Builds a native enqueue request with the same policy, timeout, and payload validation as
/// the published enqueue.
pub(crate) fn native_enqueue_request<T: Serialize>(
	def: &TaskDef<T>,
	payload: &T,
	options: EnqueueOptions,
	payload_json_size_limit: usize,
) -> Result<super::group_state::NativeEnqueueRequest, EnqueueRequestError> {
	def.policy().require_storable()?;
	let payload_json = serialize_payload_json(payload, payload_json_size_limit)
		.map_err(PayloadJsonSerializationError::into_single_payload_error)?;
	let job_id = JobId::generate().map_err(EnqueueRequestError::JobIdGeneration)?;
	let policy = def.policy();
	Ok(super::group_state::NativeEnqueueRequest {
		job_id,
		task_name: def.name().clone(),
		payload_json,
		payload_encoding: super::NativePayloadEncoding::OpaqueJson {},
		run_at_or_after: options.run_at_or_after,
		max_retries: policy.max_retries,
		timeout: match policy.timeout {
			JobTimeout::NoTimeout => StoredJobTimeout::NoTimeout,
			JobTimeout::ExpiresAfter(duration) => StoredJobTimeout::ExpiresAfter(duration),
		},
		dedupe_key: options.dedupe_key,
	})
}

enum PayloadJsonSerializationError {
	Json(serde_json::Error),
	TooLarge { actual_minimum: usize, max: usize },
}

impl PayloadJsonSerializationError {
	fn into_single_payload_error(self) -> EnqueueRequestError {
		match self {
			Self::Json(source) => EnqueueRequestError::PayloadJson(source),
			Self::TooLarge {
				actual_minimum,
				max,
			} => EnqueueRequestError::PayloadJsonTooLarge {
				actual_minimum,
				max,
			},
		}
	}
}

fn serialize_payload_json<T: Serialize + ?Sized>(
	payload: &T,
	payload_json_size_limit: usize,
) -> Result<String, PayloadJsonSerializationError> {
	match json::serialize_to_string(
		payload,
		SerializeOptions {
			limits: JsonLimits {
				max_size: payload_json_size_limit,
				max_depth: MAX_PAYLOAD_JSON_CONTAINER_DEPTH,
			},
			format: JsonFormat::Compact,
		},
	) {
		Ok(text) => Ok(text),
		Err(JsonError::TooLarge {
			actual_minimum,
			max,
		}) => Err(PayloadJsonSerializationError::TooLarge {
			actual_minimum,
			max,
		}),
		Err(error) => Err(PayloadJsonSerializationError::Json(
			error.into_serde_json_error(),
		)),
	}
}
