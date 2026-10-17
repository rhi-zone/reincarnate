// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * Web Audio API — platform audio implementation.
 *
 * Signal graph: Buffer → Voice(gain+pan) → NodeGraph → Master
 *
 * The node graph is a user-defined DAG of DSP nodes. Node 0 is the implicit
 * master output (always valid). User-created nodes connect anywhere in the
 * graph via connect(from, to). Playing a voice routes its output to a
 * designated sink node.
 *
 * Two tiers:
 *   Setup tier  — graph construction at init time: createNode, connect, disconnect, setNodeParam
 *   Hot tier    — per-frame voice control: play, stop, pause, resume, setVoiceGain, ...
 *
 * All functions use only primitive arguments — no object allocation at call site.
 */

// ---- Handle type aliases ----

// HANDWRITTEN
export type BufferHandle = number;
// HANDWRITTEN
export type NodeHandle = number;
// HANDWRITTEN
export type VoiceHandle = number;
// HANDWRITTEN
export type GroupHandle = number;

// ---- Public types ----

// HANDWRITTEN
export type NodeKind =
  | "gain" | "pan"
  | "low_pass" | "high_pass" | "band_pass" | "notch"
  | "compressor"
  | "reverb" | "delay"
  | "mixer";

/** Named parameter for a DSP node. All param values are floats. */
// HANDWRITTEN
export type ParamKind =
  | "gain"       // linear amplitude (0..∞)
  | "pan"        // stereo position (-1=L, 0=C, 1=R)
  | "cutoff"     // filter cutoff frequency (Hz)
  | "resonance"  // filter Q factor
  | "wet_mix"    // wet/dry blend (0=dry, 1=wet)
  | "decay"      // reverb tail length (seconds)
  | "delay_time" // echo delay (seconds)
  | "feedback"   // echo feedback (0..1)
  | "threshold"  // compressor threshold (dBFS, negative)
  | "ratio"      // compressor ratio (e.g. 4 = 4:1)
  | "attack"     // attack time (seconds)
  | "release"    // release time (seconds)
  | "knee";      // compressor knee width (dB)

// ---- Internal interfaces ----

interface GraphNode {
  kind: NodeKind;
  /** Entry point — connect incoming signals here. */
  inputNode: globalThis.AudioNode;
  /** Exit point — connects to downstream nodes' inputNode. */
  outputNode: globalThis.AudioNode;
  /** AudioParam references for linearRamp fade support. */
  audioParams: Map<ParamKind, AudioParam>;
}

interface PlayingVoice {
  source: AudioBufferSourceNode;
  gainNode: GainNode;
  panNode: StereoPannerNode;
  bufferId: BufferHandle;
  sinkId: NodeHandle;
  loop: boolean;
  pitch: number;
  pan: number;
  /** audioCtx.currentTime at which playback started (adjusted for offset). */
  startTime: number;
  paused: boolean;
  /** Playback position when paused, in seconds. */
  pauseOffset: number;
  /** Set to true before calling source.stop() programmatically; prevents onEnd firing. */
  stoppedProgrammatically: boolean;
  /** True once the voice finished or was stopped. Ended voices stay in `AudioState.voices` so their handle stays valid. */
  ended: boolean;
  /** Called on natural completion (buffer exhausted, not stopped/paused programmatically). */
  onEnd?: () => void;
}

// ---- AudioState ----

// HANDWRITTEN
export class AudioState {
  ctx: AudioContext | null = null;
  /** Decoded buffers. BufferHandle = index. */
  buffers: (AudioBuffer | null)[] = [];
  /** Node graph. NodeHandle 0 = master output (always valid after first loadAudio call). */
  nodes = new Map<NodeHandle, GraphNode>();
  /** Playing voices. VoiceHandle 0 = invalid. */
  voices = new Map<VoiceHandle, PlayingVoice>();
  nextNode = 1;
  nextVoice = 1;
  /** Voice groups. GroupHandle → Set of VoiceHandles. */
  groups = new Map<GroupHandle, Set<VoiceHandle>>();
  nextGroup = 1;
}

// ---- Initialization ----

/**
 * Load a single sound. Initializes the AudioContext on the first call.
 * Returns the BufferHandle (index into state.buffers) for the loaded sound.
 */
// HANDWRITTEN
export async function loadAudio(
  state: AudioState,
  _name: string,
  url: string,
): Promise<BufferHandle> {
  if (!state.ctx) {
    state.ctx = new AudioContext();

    // Node 0 = master output — a gain node wired to ctx.destination.
    const master = state.ctx.createGain();
    master.gain.value = 1;
    master.connect(state.ctx.destination);
    state.nodes.set(0, {
      kind: "gain",
      inputNode: master,
      outputNode: master,
      audioParams: new Map([["gain", master.gain]]),
    });
  }

  if (!url) throw new Error("loadAudio: empty url");
  const res = await fetch(url);
  if (!res.ok) throw new Error(`loadAudio: fetch of "${url}" failed with status ${res.status}`);
  const decoded = await state.ctx.decodeAudioData(await res.arrayBuffer());
  const bufferId = state.buffers.length;
  state.buffers.push(decoded);
  return bufferId;
}

/** Returns true if the AudioContext exists and is in the running state. */
// HANDWRITTEN
export function audioReady(state: AudioState): boolean {
  return state.ctx !== null && state.ctx.state === "running";
}

// ---- Setup tier: node graph construction ----

/** Create a DSP node. Returns its NodeHandle. Throws if the audio system is not initialized. */
// HANDWRITTEN
export function createNode(state: AudioState, kind: NodeKind): NodeHandle {
  if (!state.ctx) throw new Error("createNode: audio is not initialized");
  const ctx = state.ctx;
  let node: GraphNode;

  switch (kind) {
    case "gain": {
      const g = ctx.createGain();
      node = { kind, inputNode: g, outputNode: g, audioParams: new Map([["gain", g.gain]]) };
      break;
    }
    case "pan": {
      const p = ctx.createStereoPanner();
      node = { kind, inputNode: p, outputNode: p, audioParams: new Map([["pan", p.pan]]) };
      break;
    }
    case "low_pass": case "high_pass": case "band_pass": case "notch": {
      const f = ctx.createBiquadFilter();
      f.type = kind === "low_pass" ? "lowpass"
             : kind === "high_pass" ? "highpass"
             : kind === "band_pass" ? "bandpass"
             : "notch";
      node = { kind, inputNode: f, outputNode: f, audioParams: new Map([["cutoff", f.frequency], ["resonance", f.Q]]) };
      break;
    }
    case "compressor": {
      const c = ctx.createDynamicsCompressor();
      node = {
        kind, inputNode: c, outputNode: c,
        audioParams: new Map([
          ["threshold", c.threshold], ["ratio", c.ratio],
          ["attack", c.attack], ["release", c.release], ["knee", c.knee],
        ]),
      };
      break;
    }
    case "mixer": {
      // Web Audio naturally sums multiple inputs; a gain=1 node is the canonical mixer.
      const g = ctx.createGain();
      g.gain.value = 1;
      node = { kind, inputNode: g, outputNode: g, audioParams: new Map() };
      break;
    }
    case "reverb":
    case "delay":
      throw new Error(`createNode: "${kind}" not yet implemented`);
    default:
      throw new Error(`createNode: unknown kind "${kind as string}"`);
  }

  const id = state.nextNode++;
  state.nodes.set(id, node);
  return id;
}

/** Add a directed edge: from.output → to.input. */
// HANDWRITTEN
export function connect(state: AudioState, from: NodeHandle, to: NodeHandle): void {
  const fromNode = state.nodes.get(from);
  const toNode = state.nodes.get(to);
  if (!fromNode) throw new Error(`connect: unknown source node ${from}`);
  if (!toNode) throw new Error(`connect: unknown destination node ${to}`);
  fromNode.outputNode.connect(toNode.inputNode);
}

/** Remove a directed edge. */
// HANDWRITTEN
export function disconnect(state: AudioState, from: NodeHandle, to: NodeHandle): void {
  const fromNode = state.nodes.get(from);
  const toNode = state.nodes.get(to);
  if (!fromNode) throw new Error(`disconnect: unknown source node ${from}`);
  if (!toNode) throw new Error(`disconnect: unknown destination node ${to}`);
  fromNode.outputNode.disconnect(toNode.inputNode);
}

/**
 * Set or animate a node's parameter. Throws if kind is not valid for this node's kind.
 */
// HANDWRITTEN
export function setNodeParam(state: AudioState, nodeId: NodeHandle, kind: ParamKind, value: number, fadeMs = 0): void {
  const node = state.nodes.get(nodeId);
  if (!state.ctx) throw new Error("setNodeParam: audio is not initialized");
  if (!node) throw new Error(`setNodeParam: unknown node ${nodeId}`);
  const ap = node.audioParams.get(kind);
  if (ap === undefined) {
    throw new Error(`setNodeParam: node kind "${node.kind}" does not support param "${kind}"`);
  }
  if (fadeMs > 0) {
    ap.linearRampToValueAtTime(value, state.ctx.currentTime + fadeMs / 1000);
  } else {
    ap.value = value;
  }
}

/** Get the current value of a node parameter. Throws if node or param not found. */
// HANDWRITTEN
export function getNodeParam(state: AudioState, nodeId: NodeHandle, kind: ParamKind): number {
  const node = state.nodes.get(nodeId);
  if (!node) throw new Error(`getNodeParam: unknown node ${nodeId}`);
  const ap = node.audioParams.get(kind);
  if (ap === undefined) throw new Error(`getNodeParam: node kind "${node.kind}" does not support param "${kind}"`);
  return ap.value;
}

/** Disconnect and remove a node from the graph. */
// HANDWRITTEN
export function destroyNode(state: AudioState, nodeId: NodeHandle): void {
  const node = state.nodes.get(nodeId);
  if (!node) throw new Error(`destroyNode: unknown node ${nodeId}`);
  node.inputNode.disconnect();
  state.nodes.delete(nodeId);
}

// ---- Internal voice helper ----

function requireGroup(state: AudioState, fn: string, group: GroupHandle): Set<VoiceHandle> {
  const g = state.groups.get(group);
  if (!g) throw new Error(`${fn}: unknown group ${group}`);
  return g;
}

function requireVoice(state: AudioState, fn: string, voiceId: VoiceHandle): PlayingVoice {
  const v = state.voices.get(voiceId);
  if (!v) throw new Error(`${fn}: unknown voice ${voiceId}`);
  return v;
}

function _makeSource(
  state: AudioState,
  voiceId: VoiceHandle,
  buffer: AudioBuffer,
  gainNode: GainNode,
  loop: boolean,
  pitch: number,
  offset: number,
): AudioBufferSourceNode {
  const source = state.ctx!.createBufferSource();
  source.buffer = buffer;
  source.loop = loop;
  source.playbackRate.value = pitch;
  source.connect(gainNode);
  source.start(0, offset);
  source.onended = () => {
    const v = requireVoice(state, "onended", voiceId);
    // Ignore the end of a superseded source (pause, resume or seek replaced it) and voices that are paused or already ended.
    if (v.source !== source || v.paused || v.ended) return;
    v.ended = true;
    if (!v.stoppedProgrammatically) v.onEnd?.();
  };
  return source;
}

// ---- Hot tier: voice lifecycle ----

/**
 * Play a buffer, routing output through sinkId (a NodeHandle).
 * Returns a VoiceHandle. Throws on failure.
 * All arguments are primitives — no object allocation at the call site.
 */
// HANDWRITTEN
export function play(
  state: AudioState,
  bufferId: BufferHandle,
  sinkId: NodeHandle,
  loop: boolean,
  gain: number,
  pitch: number,
  pan: number,
  offset: number,
): VoiceHandle {
  if (!state.ctx) throw new Error("play: audio is not initialized");
  const buffer = state.buffers[bufferId];
  if (!buffer) throw new Error(`play: unknown or freed buffer ${bufferId}`);
  const sink = state.nodes.get(sinkId);
  if (!sink) throw new Error(`play: unknown sink node ${sinkId}`);
  if (state.ctx.state === "suspended") void state.ctx.resume();

  const gainNode = state.ctx.createGain();
  gainNode.gain.value = gain;
  const panNode = state.ctx.createStereoPanner();
  panNode.pan.value = pan;
  gainNode.connect(panNode);
  panNode.connect(sink.inputNode);

  const voiceId = state.nextVoice++;
  const source = _makeSource(state, voiceId, buffer, gainNode, loop, pitch, offset);
  state.voices.set(voiceId, {
    source, gainNode, panNode, bufferId, sinkId, loop, pitch, pan,
    startTime: state.ctx.currentTime - offset,
    paused: false, pauseOffset: 0,
    stoppedProgrammatically: false,
    ended: false,
  });
  return voiceId;
}

// HANDWRITTEN
export function stop(state: AudioState, voiceId: VoiceHandle): void {
  const v = requireVoice(state, "stop", voiceId);
  if (v.ended) return;
  v.stoppedProgrammatically = true;
  v.ended = true;
  v.source.stop();
}

// HANDWRITTEN
export function stopAll(state: AudioState): void {
  for (const id of [...state.voices.keys()]) stop(state, id);
}

// HANDWRITTEN
export function pause(state: AudioState, voiceId: VoiceHandle): void {
  const v = requireVoice(state, "pause", voiceId);
  if (v.ended || v.paused) return;
  if (!state.ctx) throw new Error("pause: audio is not initialized");
  v.pauseOffset = state.ctx.currentTime - v.startTime;
  v.paused = true;
  v.stoppedProgrammatically = true;
  v.source.stop();
}

// HANDWRITTEN
export function resume(state: AudioState, voiceId: VoiceHandle): void {
  const v = requireVoice(state, "resume", voiceId);
  if (v.ended || !v.paused) return;
  if (!state.ctx) throw new Error("resume: audio is not initialized");
  const buffer = state.buffers[v.bufferId];
  if (!buffer) throw new Error(`resume: buffer ${v.bufferId} of voice ${voiceId} was freed`);
  v.stoppedProgrammatically = false;
  v.source = _makeSource(state, voiceId, buffer, v.gainNode, v.loop, v.pitch, v.pauseOffset);
  v.startTime = state.ctx.currentTime - v.pauseOffset;
  v.paused = false;
}

// HANDWRITTEN
export function pauseAll(state: AudioState): void {
  for (const id of state.voices.keys()) pause(state, id);
}

// HANDWRITTEN
export function resumeAll(state: AudioState): void {
  for (const id of state.voices.keys()) resume(state, id);
}

// HANDWRITTEN
export function isPlaying(state: AudioState, voiceId: VoiceHandle): boolean {
  const v = requireVoice(state, "isPlaying", voiceId);
  return !v.ended && !v.paused;
}

// HANDWRITTEN
export function isPaused(state: AudioState, voiceId: VoiceHandle): boolean {
  const v = requireVoice(state, "isPaused", voiceId);
  return !v.ended && v.paused;
}

/** Register a callback for natural completion of a voice (not triggered by stop/pause/stopAll/stopGroup/stopNode). */
// HANDWRITTEN
export function onVoiceEnd(state: AudioState, voiceId: VoiceHandle, cb: () => void): void {
  requireVoice(state, "onVoiceEnd", voiceId).onEnd = cb;
}

// ---- Hot tier: per-voice parameter control ----

// HANDWRITTEN
export function setVoiceGain(state: AudioState, voiceId: VoiceHandle, gain: number, fadeMs = 0): void {
  const v = requireVoice(state, "setVoiceGain", voiceId);
  if (!state.ctx) throw new Error("setVoiceGain: audio is not initialized");
  if (fadeMs > 0) {
    v.gainNode.gain.linearRampToValueAtTime(gain, state.ctx.currentTime + fadeMs / 1000);
  } else {
    v.gainNode.gain.value = gain;
  }
}

// HANDWRITTEN
export function getVoiceGain(state: AudioState, voiceId: VoiceHandle): number {
  return requireVoice(state, "getVoiceGain", voiceId).gainNode.gain.value;
}

// HANDWRITTEN
export function setVoicePitch(state: AudioState, voiceId: VoiceHandle, pitch: number, fadeMs = 0): void {
  const v = requireVoice(state, "setVoicePitch", voiceId);
  if (!state.ctx) throw new Error("setVoicePitch: audio is not initialized");
  if (fadeMs > 0) {
    v.source.playbackRate.linearRampToValueAtTime(pitch, state.ctx.currentTime + fadeMs / 1000);
  } else {
    v.source.playbackRate.value = pitch;
  }
  v.pitch = pitch;
}

// HANDWRITTEN
export function getVoicePitch(state: AudioState, voiceId: VoiceHandle): number {
  return requireVoice(state, "getVoicePitch", voiceId).pitch;
}

// HANDWRITTEN
export function setVoicePan(state: AudioState, voiceId: VoiceHandle, pan: number): void {
  const v = requireVoice(state, "setVoicePan", voiceId);
  v.panNode.pan.value = pan;
  v.pan = pan;
}

// HANDWRITTEN
export function getVoicePan(state: AudioState, voiceId: VoiceHandle): number {
  return requireVoice(state, "getVoicePan", voiceId).pan;
}

/** Convenience: set master gain (equivalent to setNodeParam(state, 0, "gain", gain)). */
// HANDWRITTEN
export function setMasterGain(state: AudioState, gain: number): void {
  setNodeParam(state, 0, "gain", gain);
}

// HANDWRITTEN
export function getPosition(state: AudioState, voiceId: VoiceHandle): number {
  const v = requireVoice(state, "getPosition", voiceId);
  if (v.ended) throw new Error(`getPosition: voice ${voiceId} has ended`);
  if (!state.ctx) throw new Error("getPosition: audio is not initialized");
  return v.paused ? v.pauseOffset : state.ctx.currentTime - v.startTime;
}

// HANDWRITTEN
export function setPosition(state: AudioState, voiceId: VoiceHandle, pos: number): void {
  const v = requireVoice(state, "setPosition", voiceId);
  if (v.ended) throw new Error(`setPosition: voice ${voiceId} has ended`);
  if (!state.ctx) throw new Error("setPosition: audio is not initialized");
  const { bufferId, loop, gainNode, sinkId, pitch } = v;
  const buffer = state.buffers[bufferId];
  if (!buffer) throw new Error(`setPosition: buffer ${bufferId} of voice ${voiceId} was freed`);
  const sink = state.nodes.get(sinkId);
  if (!sink) throw new Error(`setPosition: sink node ${sinkId} of voice ${voiceId} is gone`);
  v.stoppedProgrammatically = true;
  v.source.stop();
  if (state.ctx.state === "suspended") void state.ctx.resume();
  // Reuse the existing gainNode/panNode — they're still connected to the sink.
  v.source = _makeSource(state, voiceId, buffer, gainNode, loop, pitch, pos);
  v.startTime = state.ctx.currentTime - pos;
  v.paused = false;
  v.pauseOffset = 0;
  v.stoppedProgrammatically = false;
}

/** Returns the duration in seconds of the decoded buffer. Throws if the buffer is unknown or freed. */
// HANDWRITTEN
export function bufferDuration(state: AudioState, bufferId: BufferHandle): number {
  const buffer = state.buffers[bufferId];
  if (!buffer) throw new Error(`bufferDuration: unknown or freed buffer ${bufferId}`);
  return buffer.duration;
}

/** Free a decoded buffer. Does not affect voices already playing from it. */
// HANDWRITTEN
export function destroyBuffer(state: AudioState, bufferId: BufferHandle): void {
  state.buffers[bufferId] = null;
}

// ---- Node-level bulk operations ----

/** Stop all voices currently routed to nodeId. */
// HANDWRITTEN
export function stopNode(state: AudioState, nodeId: NodeHandle): void {
  for (const [id, v] of [...state.voices.entries()]) {
    if (v.sinkId === nodeId) stop(state, id);
  }
}

/** Pause all non-paused voices currently routed to nodeId. */
// HANDWRITTEN
export function pauseNode(state: AudioState, nodeId: NodeHandle): void {
  for (const [id, v] of state.voices.entries()) {
    if (v.sinkId === nodeId && !v.ended && !v.paused) pause(state, id);
  }
}

/** Resume all paused voices currently routed to nodeId. */
// HANDWRITTEN
export function resumeNode(state: AudioState, nodeId: NodeHandle): void {
  for (const [id, v] of state.voices.entries()) {
    if (v.sinkId === nodeId && !v.ended && v.paused) resume(state, id);
  }
}

// ---- Voice groups ----

/** Create a new voice group. Returns its GroupHandle. */
// HANDWRITTEN
export function createVoiceGroup(state: AudioState): GroupHandle {
  const id = state.nextGroup++;
  state.groups.set(id, new Set());
  return id;
}

/** Add a voice to a group. */
// HANDWRITTEN
export function addToGroup(state: AudioState, group: GroupHandle, voice: VoiceHandle): void {
  requireGroup(state, "addToGroup", group).add(voice);
}

/** Remove a voice from a group. */
// HANDWRITTEN
export function removeFromGroup(state: AudioState, group: GroupHandle, voice: VoiceHandle): void {
  requireGroup(state, "removeFromGroup", group).delete(voice);
}

/** Stop all voices in a group. */
// HANDWRITTEN
export function stopGroup(state: AudioState, group: GroupHandle): void {
  const voices = requireGroup(state, "stopGroup", group);
  for (const id of [...voices]) stop(state, id);
}

/** Pause all non-paused voices in a group. */
// HANDWRITTEN
export function pauseGroup(state: AudioState, group: GroupHandle): void {
  const voices = requireGroup(state, "pauseGroup", group);
  for (const id of voices) pause(state, id);
}

/** Resume all paused voices in a group. */
// HANDWRITTEN
export function resumeGroup(state: AudioState, group: GroupHandle): void {
  const voices = requireGroup(state, "resumeGroup", group);
  for (const id of voices) resume(state, id);
}

/** Set gain for all voices in a group, with optional fade. */
// HANDWRITTEN
export function setGroupGain(state: AudioState, group: GroupHandle, gain: number, fadeMs = 0): void {
  const voices = requireGroup(state, "setGroupGain", group);
  for (const id of voices) setVoiceGain(state, id, gain, fadeMs);
}

/** Destroy a group (does not stop its voices). */
// HANDWRITTEN
export function destroyGroup(state: AudioState, groupId: GroupHandle): void {
  if (!state.groups.delete(groupId)) throw new Error(`destroyGroup: unknown group ${groupId}`);
}
