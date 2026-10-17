// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * Asynchronous events: the event types and the per-runtime queue of raised events.
 */

/**
 * The asynchronous event types, keyed by the numeric event id that extensions pass to
 * `CreateAsyncEventWithDSMap` (the manual's "Async Event Constants" table on the Async
 * Events page: EVENT_OTHER_WEB_IMAGE_LOAD 60 ... EVENT_OTHER_SYSTEM_EVENT 75), mapped to
 * the name of the `GMLObject` method that is the event handler. The handler names are the
 * ones the frontend gives these "Other" event subtypes (`other_event_name` in
 * reincarnate-frontend-gamemaker `object.rs`).
 *
 * Absent on purpose: 61 (EVENT_OTHER_WEB_SOUND_LOAD) and 76 (EVENT_OTHER_MESSAGE_EVENT)
 * are in the manual's table but have no event in the object editor, and the frontend
 * names no handler for them; Audio Playback Ended has no id in the manual.
 */
// HANDWRITTEN
export const ASYNC_EVENT_HANDLERS: ReadonlyMap<number, string> = new Map([
  [60, "asyncimageloaded"],
  [62, "asynchttp"],
  [63, "asyncdialog"],
  [66, "asynciap"],
  [67, "asynccloud"],
  [68, "asyncnetworking"],
  [69, "asyncsteam"],
  [70, "asyncsocial"],
  [71, "asyncpushnotification"],
  [72, "asyncsaveload"],
  [73, "asyncaudiorecording"],
  [74, "asyncaudioplayback"],
  [75, "asyncsystem"],
]);

/** An asynchronous event that has been raised and not yet dispatched. */
// HANDWRITTEN
export interface PendingAsyncEvent {
  /** DS map handle that becomes `async_load` while the event runs. The queue owns it. */
  readonly map: number;
  /** Key of `ASYNC_EVENT_HANDLERS`. */
  readonly eventType: number;
}

/** Per-runtime asynchronous event state. */
// HANDWRITTEN
export class AsyncState {
  /** Raised events awaiting dispatch, oldest first. */
  pending: PendingAsyncEvent[] = [];
  /** Return code of the first `game_end` call; null until `game_end` is called. */
  gameEndCode: number | null = null;
  /** The Game End event has run. */
  gameEndPerformed = false;
}
