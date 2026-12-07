use super::{
	COALESCING_CACHE_EPOCH_KEY_PART, COALESCING_CACHE_MUTEX_KEY_PART,
	COALESCING_CACHE_VALUE_KEY_PART, CoalescingCacheKey, CoordinationKeyError, CounterKey, CronKey,
	FLEET_CACHE_KEY_PART, FLEET_COUNTER_KEY_PART, FLEET_CRON_KEY_PART, FLEET_MUTEX_KEY_PART,
	FLEET_ONCE_COMPLETION_KEY_PART, FLEET_ONCE_KEY_PART, FLEET_ONCE_MUTEX_KEY_PART,
	FLEET_SEMAPHORE_KEY_PART, FLEET_SEMAPHORE_SLOTS_KEY_PART, FLEET_THROTTLER_KEY_PART,
	FLEET_TOPIC_KEY_PART, KvKeyError, KvKeyPrefix, LeaseKey, MutexKey, OnceKey, RootKey,
	SemaphoreKey, SubscriptionKey, TOPIC_CURSOR_KEY_PART, TOPIC_EVENTS_KEY_PART,
	TOPIC_POLLING_MUTEX_KEY_PART, TOPIC_SEQUENCE_KEY_PART, TOPIC_SUBSCRIPTIONS_KEY_PART,
	ThrottlerKey, TopicKey,
};

pub(super) fn build_counter_prefix(
	root_key: &RootKey,
	counter_key: &CounterKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_COUNTER_KEY_PART,
		counter_key.as_str(),
	])
}

pub(super) fn build_topic_sequence_prefix(
	root_key: &RootKey,
	topic_key: &TopicKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_TOPIC_KEY_PART,
		topic_key.as_str(),
		TOPIC_SEQUENCE_KEY_PART,
	])
}

pub(super) fn build_topic_events_prefix(
	root_key: &RootKey,
	topic_key: &TopicKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_TOPIC_KEY_PART,
		topic_key.as_str(),
		TOPIC_EVENTS_KEY_PART,
	])
}

pub(super) fn build_subscription_cursor_prefix(
	root_key: &RootKey,
	topic_key: &TopicKey,
	subscription_key: &SubscriptionKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_TOPIC_KEY_PART,
		topic_key.as_str(),
		TOPIC_SUBSCRIPTIONS_KEY_PART,
		subscription_key.as_str(),
		TOPIC_CURSOR_KEY_PART,
	])
}

pub(super) fn build_subscription_polling_mutex_lease_key(
	root_key: &RootKey,
	topic_key: &TopicKey,
	subscription_key: &SubscriptionKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	LeaseKey::from_parts([
		root_key.as_str(),
		FLEET_TOPIC_KEY_PART,
		topic_key.as_str(),
		TOPIC_SUBSCRIPTIONS_KEY_PART,
		subscription_key.as_str(),
		TOPIC_POLLING_MUTEX_KEY_PART,
	])
}

pub(crate) fn build_mutex_lease_key(
	root_key: &RootKey,
	mutex_key: &MutexKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	LeaseKey::from_parts([root_key.as_str(), FLEET_MUTEX_KEY_PART, mutex_key.as_str()])
}

pub(crate) fn native_fresh_mutex_lease_key(
	mutex_key: &MutexKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	LeaseKey::from_parts([
		crate::contract::constants::NATIVE_MUTEX_LEASE_KEY_PREFIX,
		mutex_key.as_str(),
	])
}

pub(crate) fn build_cron_mutex_lease_key(
	root_key: &RootKey,
	cron_key: &CronKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	LeaseKey::from_parts([root_key.as_str(), FLEET_CRON_KEY_PART, cron_key.as_str()])
}

pub(crate) fn native_fresh_cron_lease_key(
	cron_key: &CronKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	LeaseKey::from_parts([
		crate::contract::constants::NATIVE_CRON_LEASE_KEY_PREFIX,
		cron_key.as_str(),
	])
}

pub(super) fn build_coalescing_cache_entry_prefix(
	root_key: &RootKey,
	cache_key: &CoalescingCacheKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_CACHE_KEY_PART,
		cache_key.as_str(),
		COALESCING_CACHE_VALUE_KEY_PART,
	])
}

pub(super) fn build_coalescing_cache_epoch_prefix(
	root_key: &RootKey,
	cache_key: &CoalescingCacheKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_CACHE_KEY_PART,
		cache_key.as_str(),
		COALESCING_CACHE_EPOCH_KEY_PART,
	])
}

pub(super) fn build_coalescing_cache_mutex_lease_key<S, I>(
	root_key: &RootKey,
	cache_key: &CoalescingCacheKey,
	key_parts: I,
) -> Result<LeaseKey, CoordinationKeyError>
where
	S: AsRef<str>,
	I: IntoIterator<Item = S>,
{
	let mut parts = vec![
		root_key.as_str().to_owned(),
		FLEET_CACHE_KEY_PART.to_owned(),
		cache_key.as_str().to_owned(),
		COALESCING_CACHE_MUTEX_KEY_PART.to_owned(),
	];
	parts.extend(key_parts.into_iter().map(|part| part.as_ref().to_owned()));
	LeaseKey::from_parts(parts)
}

pub(super) fn validated_cache_key_parts<S, I>(key_parts: I) -> Result<Vec<String>, KvKeyError>
where
	S: AsRef<str>,
	I: IntoIterator<Item = S>,
{
	let key_parts = key_parts
		.into_iter()
		.map(|part| part.as_ref().to_owned())
		.collect::<Vec<_>>();
	KvKeyPrefix::from_parts(
		std::iter::once(crate::contract::constants::FLEET_KEY_VALIDATION_PART)
			.chain(key_parts.iter().map(String::as_str)),
	)?;
	Ok(key_parts)
}

pub(super) fn build_semaphore_slots_prefix(
	root_key: &RootKey,
	semaphore_key: &SemaphoreKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_SEMAPHORE_KEY_PART,
		FLEET_SEMAPHORE_SLOTS_KEY_PART,
		semaphore_key.as_str(),
	])
}

pub(super) fn build_throttler_state_prefix(
	root_key: &RootKey,
	throttler_key: &ThrottlerKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_THROTTLER_KEY_PART,
		throttler_key.as_str(),
	])
}

pub(super) fn build_once_completion_prefix(
	root_key: &RootKey,
	once_key: &OnceKey,
) -> Result<KvKeyPrefix, KvKeyError> {
	KvKeyPrefix::from_parts([
		root_key.as_str(),
		FLEET_ONCE_KEY_PART,
		FLEET_ONCE_COMPLETION_KEY_PART,
		once_key.as_str(),
	])
}

pub(super) fn build_once_mutex_lease_key(
	root_key: &RootKey,
	once_key: &OnceKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	LeaseKey::from_parts([
		root_key.as_str(),
		FLEET_ONCE_KEY_PART,
		FLEET_ONCE_MUTEX_KEY_PART,
		once_key.as_str(),
	])
}
