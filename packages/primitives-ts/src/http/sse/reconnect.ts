export type SseReconnectPolicy = {
	readonly maxAttempts: number;
	readonly delayMillis: number;
	readonly maxDelayMillis: number;
};

export type SseResumeState = {
	readonly remainingAttempts: number;
	readonly delayMillis: number;
	readonly lastEventId: string;
};

export function readResumeFields(
	state: SseResumeState,
	fields: {
		readonly retryMillis: bigint | null;
		readonly lastEventId: string;
		readonly policy: SseReconnectPolicy;
	},
): SseResumeState {
	const { retryMillis, policy, lastEventId } = fields;
	const delayMillis =
		retryMillis === null
			? state.delayMillis
			: retryMillis > BigInt(policy.maxDelayMillis)
				? policy.maxDelayMillis
				: retryMillis < BigInt(policy.delayMillis)
					? policy.delayMillis
					: Number(retryMillis);
	return delayMillis === state.delayMillis &&
		lastEventId === state.lastEventId
		? state
		: { ...state, delayMillis, lastEventId };
}

/** Each new request after a disconnect consumes one attempt from the connection's lifetime budget. */
export function takeReconnectAttempt(
	state: SseResumeState,
): SseResumeState | undefined {
	return state.remainingAttempts === 0
		? undefined
		: { ...state, remainingAttempts: state.remainingAttempts - 1 };
}
