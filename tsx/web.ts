import type { CameraBackend, CameraDeviceBackend, PreviewBackend, RecordingSessionBackend } from "./backend";
import { cameraError, type CameraError } from "./errors";
import type {
  CameraInfo,
  CameraPosition,
  Frame,
  Orientation,
  PermissionState,
  Photo,
  PhotoOptions,
  Recording,
  RecordingOptions,
  Resolution,
} from "./options";

type WebPermissionState = "granted" | "denied" | "prompt";

export interface WebTimeouts {
  ask: number;
  frame: number;
  stop: number;
  play: number;
  encode: number;
}

export interface WebBackendOptions {
  timeouts?: Partial<WebTimeouts>;
}

interface WebPermissionsService {
  query(descriptor: { name: string }): Promise<{ state?: unknown }>;
}

interface WebDeviceInfo {
  deviceId: string;
  kind: string;
  label: string;
}

interface WebTrackSettings {
  width?: number;
  height?: number;
  frameRate?: number;
  deviceId?: string;
}

interface WebTrack {
  readonly kind?: string;
  readonly readyState?: string;
  stop(): void;
  getSettings(): WebTrackSettings;
  getCapabilities?(): { facingMode?: unknown };
  applyConstraints?(constraints: Record<string, unknown>): Promise<void>;
  addEventListener?(type: string, listener: () => void): void;
  removeEventListener?(type: string, listener: () => void): void;
}

interface WebStream {
  getTracks(): WebTrack[];
  getVideoTracks?(): WebTrack[];
  getAudioTracks?(): WebTrack[];
  addTrack?(track: WebTrack): void;
  removeTrack?(track: WebTrack): void;
}

interface WebMediaDevices {
  getUserMedia(constraints: Record<string, unknown>): Promise<WebStream>;
  enumerateDevices?(): Promise<WebDeviceInfo[]>;
}

interface WebBlob {
  readonly type: string;
  readonly size?: number;
  arrayBuffer(): Promise<ArrayBuffer>;
}

interface WebVideoElement {
  srcObject: unknown;
  muted: boolean;
  playsInline: boolean;
  autoplay: boolean;
  readonly videoWidth: number;
  readonly videoHeight: number;
  readonly readyState: number;
  play(): Promise<void>;
  pause?(): void;
  requestVideoFrameCallback?(callback: () => void): number;
  style?: Record<string, string>;
  setAttribute?(name: string, value: string): void;
  remove?(): void;
}

interface WebCanvasContext {
  drawImage(image: unknown, dx: number, dy: number, dw: number, dh: number): void;
  getImageData(sx: number, sy: number, sw: number, sh: number): { data: ArrayLike<number> };
}

interface WebCanvas {
  width: number;
  height: number;
  getContext(type: string, options?: { willReadFrequently?: boolean }): WebCanvasContext | null;
  toBlob(callback: (blob: WebBlob | null) => void, type?: string): void;
}

interface WebDocument {
  createElement(tag: "video" | "canvas"): WebVideoElement | WebCanvas;
  body?: { appendChild(node: unknown): void; removeChild(node: unknown): void } | null;
}

interface WebImageCapture {
  takePhoto(settings?: { imageWidth?: number; imageHeight?: number }): Promise<WebBlob>;
}

interface WebImageCaptureConstructor {
  new (track: WebTrack): WebImageCapture;
}

interface WebImageBitmap {
  readonly width: number;
  readonly height: number;
  close?(): void;
}

interface WebImageBitmapFactory {
  (blob: WebBlob): Promise<WebImageBitmap>;
}

interface WebMediaRecorder {
  readonly mimeType: string;
  readonly state: string;
  ondataavailable: ((event: { data: WebBlob }) => void) | null;
  onstop: ((event?: unknown) => void) | null;
  onerror: ((event?: unknown) => void) | null;
  start(): void;
  stop(): void;
}

interface WebMediaRecorderConstructor {
  new (stream: WebStream, options?: { mimeType?: string }): WebMediaRecorder;
  isTypeSupported?(type: string): boolean;
}

interface WebScreenOrientation {
  readonly type?: string;
  readonly angle?: number;
  lock?(orientation: string): Promise<void>;
  unlock?(): void;
}

interface WebScreen {
  readonly orientation?: WebScreenOrientation;
}

interface BrowserGlobals {
  navigator?: {
    permissions?: WebPermissionsService;
    mediaDevices?: WebMediaDevices;
  };
  document?: WebDocument;
  MediaRecorder?: WebMediaRecorderConstructor;
  ImageCapture?: WebImageCaptureConstructor;
  createImageBitmap?: WebImageBitmapFactory;
  screen?: WebScreen;
}

const DEFAULT_TIMEOUTS: WebTimeouts = {
  ask: 60_000,
  frame: 1_000,
  stop: 5_000,
  play: 5_000,
  encode: 5_000,
};
const QUERY_WAIT_MS = 5_000;
const LOCK_WAIT_MS = 5_000;
const PHOTO_MIMES = new Set(["image/jpeg", "image/png", "image/webp"]);
const RECORDING_MIMES = [
  "video/mp4",
  "video/mp4;codecs=avc1,mp4a.40.2",
  "video/webm",
  "video/webm;codecs=vp8,opus",
  "video/webm;codecs=vp9,opus",
];

class TimeoutError extends Error {
  constructor() {
    super("timed out");
    this.name = "TimeoutError";
  }
}

function browser(): BrowserGlobals {
  return globalThis as unknown as BrowserGlobals;
}

export function webBackend(options: WebBackendOptions = {}): CameraBackend {
  return new WebBackend({ ...DEFAULT_TIMEOUTS, ...options.timeouts });
}

function withTimeout<T>(promise: Promise<T>, ms: number, onLate?: (value: T) => void): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      reject(new TimeoutError());
    }, ms);
    promise.then(
      (value) => {
        clearTimeout(timer);
        if (settled) {
          onLate?.(value);
          return;
        }
        settled = true;
        resolve(value);
      },
      (error: unknown) => {
        clearTimeout(timer);
        if (settled) return;
        settled = true;
        reject(error);
      },
    );
  });
}

function mediaErrorName(error: unknown): string {
  const raw = (error ?? {}) as { name?: unknown };
  return typeof raw.name === "string" ? raw.name : "";
}

function mapMediaError(error: unknown, audio: boolean): CameraError {
  if (error instanceof TimeoutError) return cameraError("ERR_CAMERA_BACKEND");
  const name = mediaErrorName(error);
  switch (name) {
    case "NotAllowedError":
    case "PermissionDeniedError":
    case "SecurityError":
      return cameraError(audio ? "ERR_CAMERA_MIC_PERMISSION_DENIED" : "ERR_CAMERA_PERMISSION_DENIED");
    case "NotFoundError":
    case "DevicesNotFoundError":
      return cameraError("ERR_CAMERA_NOT_AVAILABLE");
    case "NotReadableError":
    case "TrackStartError":
      return cameraError("ERR_CAMERA_DEVICE_BUSY");
    case "OverconstrainedError":
    case "ConstraintNotSatisfiedError":
      return cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    default:
      return cameraError("ERR_CAMERA_BACKEND");
  }
}

function permissionFromState(state: unknown): PermissionState {
  if (state === "granted") return "granted";
  if (state === "denied") return "denied";
  return "not-determined";
}

function stopTrack(track: WebTrack): void {
  try {
    track.stop();
  } catch {
    return;
  }
}

function stopStream(stream: WebStream): void {
  for (const track of stream.getTracks()) stopTrack(track);
}

async function askMedia(
  media: WebMediaDevices,
  constraints: Record<string, unknown>,
  timeoutMs: number,
): Promise<WebStream> {
  return withTimeout(media.getUserMedia(constraints), timeoutMs, (stream) => stopStream(stream));
}

function facingPosition(mode: unknown): CameraPosition | null {
  if (mode === undefined || mode === null) return null;
  const modes: unknown[] = Array.isArray(mode) ? mode : [mode];
  if (modes.length === 0) return null;
  if (modes.includes("user")) return "front";
  if (modes.includes("environment")) return "back";
  return "external";
}

function positionFromLabel(label: string): CameraPosition {
  const lower = label.toLowerCase();
  if (lower.includes("back") || lower.includes("rear") || lower.includes("environment")) return "back";
  if (lower.includes("external") || lower.includes("usb") || lower.includes("virtual")) return "external";
  return "front";
}

function orientationOfScreen(screen: WebScreen | undefined): Orientation {
  const orientation = screen?.orientation;
  if (orientation === undefined) return "portrait-up";
  switch (orientation.type) {
    case "portrait-primary":
      return "portrait-up";
    case "portrait-secondary":
      return "portrait-down";
    case "landscape-primary":
      return "landscape-left";
    case "landscape-secondary":
      return "landscape-right";
    default:
      break;
  }
  switch (orientation.angle) {
    case 90:
      return "landscape-left";
    case 180:
      return "portrait-down";
    case 270:
      return "landscape-right";
    default:
      return "portrait-up";
  }
}

function screenLockType(orientation: Orientation): string {
  switch (orientation) {
    case "portrait-up":
      return "portrait-primary";
    case "portrait-down":
      return "portrait-secondary";
    case "landscape-left":
      return "landscape-primary";
    case "landscape-right":
      return "landscape-secondary";
  }
}

function exactValue(constraint: unknown): number | undefined {
  if (typeof constraint !== "object" || constraint === null) return undefined;
  const value = (constraint as { exact?: unknown }).exact;
  return typeof value === "number" ? value : undefined;
}

function mimeContainer(mime: string): string {
  return mime.split(";")[0].trim().toLowerCase();
}

function recordingCandidates(ctor: WebMediaRecorderConstructor, requested: string | undefined): string[] {
  const isSupported = ctor.isTypeSupported;
  const probe =
    typeof isSupported === "function"
      ? (type: string): boolean => {
          try {
            return isSupported.call(ctor, type);
          } catch {
            return false;
          }
        }
      : undefined;
  if (requested !== undefined) {
    if (probe !== undefined && !probe(requested)) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    return [requested];
  }
  const candidates = RECORDING_MIMES.filter((type) => probe === undefined || probe(type));
  if (candidates.length === 0) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
  return candidates;
}

function attachVideo(video: WebVideoElement, document: WebDocument): boolean {
  video.muted = true;
  video.playsInline = true;
  video.autoplay = true;
  video.setAttribute?.("playsinline", "");
  video.setAttribute?.("aria-hidden", "true");
  const style = video.style;
  if (style !== undefined) {
    style.position = "fixed";
    style.left = "0";
    style.top = "0";
    style.width = "2px";
    style.height = "2px";
    style.opacity = "0.01";
    style.pointerEvents = "none";
  }
  if (document.body === undefined || document.body === null) return false;
  try {
    document.body.appendChild(video);
    return true;
  } catch {
    return false;
  }
}

function removeVideo(video: WebVideoElement, document: WebDocument, attached: boolean): void {
  if (attached) {
    try {
      document.body?.removeChild(video);
    } catch {}
  }
  try {
    video.pause?.();
  } catch {}
  try {
    video.srcObject = null;
  } catch {}
  try {
    video.remove?.();
  } catch {}
}

function waitForPolling(video: WebVideoElement, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  return new Promise<boolean>((resolve) => {
    const check = (): void => {
      if (video.readyState >= 2 && video.videoWidth > 0) {
        resolve(true);
        return;
      }
      if (Date.now() >= deadline) {
        resolve(false);
        return;
      }
      setTimeout(check, 16);
    };
    check();
  });
}

function waitForFrame(video: WebVideoElement, timeoutMs: number): Promise<boolean> {
  const callback = video.requestVideoFrameCallback;
  if (typeof callback !== "function") {
    if (video.readyState >= 2 && video.videoWidth > 0) return Promise.resolve(true);
    return waitForPolling(video, timeoutMs);
  }
  return new Promise<boolean>((resolve) => {
    let settled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const finish = (value: boolean): void => {
      if (settled) return;
      settled = true;
      if (timer !== undefined) clearTimeout(timer);
      resolve(value);
    };
    timer = setTimeout(() => finish(video.readyState >= 2 && video.videoWidth > 0), timeoutMs);
    try {
      callback.call(video, () => finish(true));
    } catch {
      finish(video.readyState >= 2 && video.videoWidth > 0);
    }
  });
}

function canvasBlob(canvas: WebCanvas, mime: string, timeoutMs: number): Promise<WebBlob | null> {
  return new Promise<WebBlob | null>((resolve, reject) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      reject(new TimeoutError());
    }, timeoutMs);
    try {
      canvas.toBlob((blob) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(blob);
      }, mime);
    } catch (error) {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      reject(error);
    }
  });
}

function concatBytes(parts: Uint8Array[]): Uint8Array {
  let total = 0;
  for (const part of parts) total += part.length;
  const out = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

class WebBackend implements CameraBackend {
  private readonly timeouts: WebTimeouts;
  private readonly positions = new Map<string, CameraPosition>();

  constructor(timeouts: WebTimeouts) {
    this.timeouts = timeouts;
  }

  async permission(): Promise<PermissionState> {
    const service = browser().navigator?.permissions;
    if (service === undefined || typeof service.query !== "function") return "not-determined";
    try {
      const status = await withTimeout(service.query({ name: "camera" }), QUERY_WAIT_MS);
      return permissionFromState(status?.state);
    } catch {
      return "not-determined";
    }
  }

  async requestPermission(): Promise<PermissionState> {
    const current = await this.permission();
    if (current === "denied") throw cameraError("ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED");
    const media = browser().navigator?.mediaDevices;
    if (media === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    try {
      const stream = await askMedia(media, { video: true }, this.timeouts.ask);
      stopStream(stream);
      return "granted";
    } catch (error) {
      if (error instanceof TimeoutError) return "not-determined";
      throw mapMediaError(error, false);
    }
  }

  async devices(): Promise<CameraInfo[]> {
    const media = browser().navigator?.mediaDevices;
    const enumerate = media?.enumerateDevices;
    if (media === undefined || typeof enumerate !== "function") {
      throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    }
    let list: WebDeviceInfo[];
    try {
      list = await withTimeout(enumerate.call(media), QUERY_WAIT_MS);
    } catch (error) {
      throw mapMediaError(error, false);
    }
    const devices: CameraInfo[] = [];
    let index = 0;
    for (const info of list) {
      if (info.kind !== "videoinput" || info.deviceId === "") continue;
      index += 1;
      const label = typeof info.label === "string" ? info.label.trim() : "";
      const position = this.positions.get(info.deviceId) ?? positionFromLabel(label);
      devices.push({
        id: info.deviceId,
        name: label !== "" ? label : `Camera ${index}`,
        position,
      });
    }
    return devices;
  }

  async openDevice(id: string): Promise<CameraDeviceBackend> {
    if (id === "") throw cameraError("ERR_CAMERA_INVALID_ARGUMENT");
    const media = browser().navigator?.mediaDevices;
    if (media === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    const document = browser().document;
    if (document === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    let stream: WebStream;
    try {
      stream = await askMedia(media, { video: { deviceId: { exact: id } }, audio: false }, this.timeouts.ask);
    } catch (error) {
      if (error instanceof TimeoutError) throw cameraError("ERR_CAMERA_BACKEND");
      const name = mediaErrorName(error);
      if (name === "OverconstrainedError" || name === "ConstraintNotSatisfiedError") {
        const constraint = (error as { constraint?: unknown } | null)?.constraint;
        if (constraint === undefined || constraint === "deviceId") {
          throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
        }
        throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
      }
      throw mapMediaError(error, false);
    }
    const tracks = stream.getTracks();
    const videoTracks =
      typeof stream.getVideoTracks === "function"
        ? stream.getVideoTracks()
        : tracks.filter((track) => track.kind === "video");
    const track = videoTracks[0];
    if (track === undefined) {
      stopStream(stream);
      throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    }
    for (const other of tracks) {
      if (other !== track) stopTrack(other);
    }
    try {
      const position = facingPosition(track.getCapabilities?.()?.facingMode);
      if (position !== null) this.positions.set(id, position);
    } catch {}
    let video: WebVideoElement;
    try {
      video = document.createElement("video") as WebVideoElement;
    } catch {
      stopStream(stream);
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    let attached = false;
    try {
      attached = attachVideo(video, document);
      video.srcObject = stream;
      await withTimeout(video.play(), this.timeouts.play);
    } catch {
      removeVideo(video, document, attached);
      stopStream(stream);
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    return new WebDevice(this.timeouts, track, stream, video, document, attached);
  }
}

class WebDevice implements CameraDeviceBackend {
  readonly timeouts: WebTimeouts;
  readonly stream: WebStream;
  readonly video: WebVideoElement;
  private readonly track: WebTrack;
  private readonly document: WebDocument;
  private readonly attached: boolean;
  private closed = false;
  private ended = false;
  private muted = false;
  private recording: WebRecording | null = null;
  private orientationLocked = false;
  private readonly onEnded = (): void => {
    this.ended = true;
    this.recording?.interrupt();
  };
  private readonly onMute = (): void => {
    this.muted = true;
    this.recording?.interrupt();
  };
  private readonly onUnmute = (): void => {
    this.muted = false;
  };

  constructor(
    timeouts: WebTimeouts,
    track: WebTrack,
    stream: WebStream,
    video: WebVideoElement,
    document: WebDocument,
    attached: boolean,
  ) {
    this.timeouts = timeouts;
    this.track = track;
    this.stream = stream;
    this.video = video;
    this.document = document;
    this.attached = attached;
    track.addEventListener?.("ended", this.onEnded);
    track.addEventListener?.("mute", this.onMute);
    track.addEventListener?.("unmute", this.onUnmute);
  }

  ensureUsable(): void {
    if (this.closed) throw cameraError("ERR_CAMERA_ALREADY_RESOLVED");
    if (this.ended) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    if (this.muted) throw cameraError("ERR_CAMERA_INTERRUPTED");
  }

  trackSize(): Resolution {
    const settings = this.track.getSettings();
    const width =
      typeof settings.width === "number" && settings.width > 0 ? settings.width : this.video.videoWidth;
    const height =
      typeof settings.height === "number" && settings.height > 0 ? settings.height : this.video.videoHeight;
    return { width: width > 0 ? width : 0, height: height > 0 ? height : 0 };
  }

  orientation(): Orientation {
    return orientationOfScreen(browser().screen);
  }

  clearRecording(recording: WebRecording): void {
    if (this.recording === recording) this.recording = null;
  }

  releaseOrientationLock(): void {
    if (!this.orientationLocked) return;
    this.orientationLocked = false;
    try {
      browser().screen?.orientation?.unlock?.();
    } catch {
      return;
    }
  }

  async applyConstraints(requested: Record<string, unknown>): Promise<void> {
    if (typeof this.track.applyConstraints !== "function") {
      throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    }
    try {
      await this.track.applyConstraints(requested);
    } catch {
      this.ensureUsable();
      throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    }
    this.ensureUsable();
    const settings = this.track.getSettings();
    const width = exactValue(requested.width);
    const height = exactValue(requested.height);
    const frameRate = exactValue(requested.frameRate);
    if (width !== undefined && settings.width !== width) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    if (height !== undefined && settings.height !== height) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    if (frameRate !== undefined && settings.frameRate !== frameRate) {
      throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    }
  }

  async capturePhoto(options: PhotoOptions = {}): Promise<Photo> {
    if (options.mime === "") throw cameraError("ERR_CAMERA_INVALID_ARGUMENT");
    this.ensureUsable();
    const mime = options.mime ?? "image/jpeg";
    if (!PHOTO_MIMES.has(mime)) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    const requested = options.resolution;
    if (requested !== undefined) {
      if (requested.width <= 0 || requested.height <= 0) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
      if (this.recording !== null) {
        const current = this.trackSize();
        if (current.width !== requested.width || current.height !== requested.height) {
          throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
        }
      } else {
        await this.applyConstraints({
          width: { exact: requested.width },
          height: { exact: requested.height },
        });
      }
    }
    const size = requested ?? this.trackSize();
    if (mime === "image/jpeg" && requested === undefined) {
      const captured = await this.tryImageCapture(size);
      if (captured !== null) return captured;
    }
    return this.canvasPhoto(mime, size);
  }

  async startPreview(): Promise<PreviewBackend> {
    this.ensureUsable();
    return new WebPreview(this);
  }

  async startRecording(options: RecordingOptions = {}): Promise<RecordingSessionBackend> {
    if (options.mime === "" || options.fps === 0) throw cameraError("ERR_CAMERA_INVALID_ARGUMENT");
    this.ensureUsable();
    if (this.recording !== null) throw cameraError("ERR_CAMERA_IN_PROGRESS");
    const requested = options.resolution;
    if (requested !== undefined && (requested.width <= 0 || requested.height <= 0)) {
      throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    }
    if (options.orientation !== undefined) await this.lockForRecording(options.orientation);
    try {
      if (requested !== undefined || options.fps !== undefined) {
        const constraints: Record<string, unknown> = {};
        if (requested !== undefined) {
          constraints.width = { exact: requested.width };
          constraints.height = { exact: requested.height };
        }
        if (options.fps !== undefined) constraints.frameRate = { exact: options.fps };
        await this.applyConstraints(constraints);
      }
      const resolution = requested ?? this.trackSize();
      if (resolution.width <= 0 || resolution.height <= 0) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
      const Recorder = browser().MediaRecorder;
      if (Recorder === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
      const candidates = recordingCandidates(Recorder, options.mime);
      const audioTracks: WebTrack[] = [];
      const releaseAudio = (): void => {
        for (const track of audioTracks) {
          try {
            this.stream.removeTrack?.(track);
          } catch {}
          stopTrack(track);
        }
        audioTracks.length = 0;
      };
      try {
        if (options.audio === true) {
          const media = browser().navigator?.mediaDevices;
          if (media === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
          let audioStream: WebStream;
          try {
            audioStream = await askMedia(media, { audio: true }, this.timeouts.ask);
          } catch (error) {
            if (error instanceof TimeoutError) throw cameraError("ERR_CAMERA_BACKEND");
            throw mapMediaError(error, true);
          }
          const tracks = audioStream.getTracks();
          const audio =
            typeof audioStream.getAudioTracks === "function"
              ? audioStream.getAudioTracks()
              : tracks.filter((track) => track.kind === "audio");
          for (const track of tracks) {
            if (!audio.includes(track)) stopTrack(track);
          }
          if (audio.length === 0) {
            stopStream(audioStream);
            throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
          }
          if (typeof this.stream.addTrack !== "function") {
            stopStream(audioStream);
            throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
          }
          for (const track of audio) {
            audioTracks.push(track);
            this.stream.addTrack(track);
          }
          this.ensureUsable();
        }
        let recorder: WebMediaRecorder | undefined;
        let chosen = "";
        for (const candidate of candidates) {
          try {
            recorder = new Recorder(this.stream, { mimeType: candidate });
            chosen = candidate;
            break;
          } catch (error) {
            if (mediaErrorName(error) === "NotSupportedError") continue;
            throw cameraError("ERR_CAMERA_BACKEND");
          }
        }
        if (recorder === undefined) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
        const actual =
          typeof recorder.mimeType === "string" && recorder.mimeType !== "" ? recorder.mimeType : chosen;
        if (options.mime !== undefined && mimeContainer(actual) !== mimeContainer(options.mime)) {
          throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
        }
        const session = new WebRecording(this, recorder, actual, resolution, audioTracks);
        session.start();
        this.recording = session;
        return session;
      } catch (error) {
        releaseAudio();
        throw error;
      }
    } catch (error) {
      this.releaseOrientationLock();
      throw error;
    }
  }

  async close(): Promise<void> {
    if (this.closed) throw cameraError("ERR_CAMERA_ALREADY_RESOLVED");
    this.closed = true;
    const recording = this.recording;
    this.recording = null;
    recording?.interrupt();
    this.track.removeEventListener?.("ended", this.onEnded);
    this.track.removeEventListener?.("mute", this.onMute);
    this.track.removeEventListener?.("unmute", this.onUnmute);
    this.releaseOrientationLock();
    stopStream(this.stream);
    removeVideo(this.video, this.document, this.attached);
  }

  private async lockForRecording(orientation: Orientation): Promise<void> {
    const screenOrientation = browser().screen?.orientation;
    if (screenOrientation === undefined || typeof screenOrientation.lock !== "function") {
      throw cameraError("ERR_CAMERA_ORIENTATION_UNSUPPORTED");
    }
    try {
      const locking = screenOrientation.lock(screenLockType(orientation));
      await withTimeout(Promise.resolve(locking), LOCK_WAIT_MS);
    } catch {
      throw cameraError("ERR_CAMERA_ORIENTATION_UNSUPPORTED");
    }
    this.orientationLocked = true;
  }

  private async tryImageCapture(fallbackSize: Resolution): Promise<Photo | null> {
    const Capture = browser().ImageCapture;
    if (Capture === undefined) return null;
    try {
      const capture = new Capture(this.track);
      const blob = await withTimeout(capture.takePhoto(), this.timeouts.play);
      if (blob === null || blob === undefined) return null;
      if (typeof blob.type !== "string" || blob.type.toLowerCase() !== "image/jpeg") return null;
      this.ensureUsable();
      const data = new Uint8Array(await blob.arrayBuffer());
      let resolution = fallbackSize;
      const decode = browser().createImageBitmap;
      if (typeof decode === "function") {
        try {
          const bitmap = await withTimeout(decode(blob), this.timeouts.play);
          if (bitmap.width > 0 && bitmap.height > 0) {
            resolution = { width: bitmap.width, height: bitmap.height };
          }
          bitmap.close?.();
        } catch {
          resolution = fallbackSize;
        }
      }
      return { data, mime: "image/jpeg", resolution, orientation: this.orientation() };
    } catch {
      return null;
    }
  }

  private async canvasPhoto(mime: string, size: Resolution): Promise<Photo> {
    this.ensureUsable();
    const document = browser().document;
    if (document === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    const ready = await waitForFrame(this.video, this.timeouts.frame);
    if (!ready) {
      this.ensureUsable();
      throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    }
    this.ensureUsable();
    const width = size.width > 0 ? size.width : this.video.videoWidth;
    const height = size.height > 0 ? size.height : this.video.videoHeight;
    if (width <= 0 || height <= 0) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    const canvas = document.createElement("canvas") as WebCanvas;
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (context === null) throw cameraError("ERR_CAMERA_BACKEND");
    try {
      context.drawImage(this.video, 0, 0, width, height);
    } catch {
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    let blob: WebBlob | null;
    try {
      blob = await canvasBlob(canvas, mime, this.timeouts.encode);
    } catch {
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    if (blob === null) throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    if (typeof blob.type !== "string" || blob.type.toLowerCase() !== mime) {
      throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
    }
    let data: Uint8Array;
    try {
      data = new Uint8Array(await blob.arrayBuffer());
    } catch {
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    return { data, mime, resolution: { width, height }, orientation: this.orientation() };
  }
}

class WebPreview implements PreviewBackend {
  private readonly device: WebDevice;
  private closed = false;
  private surface: { canvas: WebCanvas; context: WebCanvasContext } | undefined;

  constructor(device: WebDevice) {
    this.device = device;
  }

  async nextFrame(): Promise<Frame> {
    if (this.closed) throw cameraError("ERR_CAMERA_ALREADY_RESOLVED");
    this.device.ensureUsable();
    const video = this.device.video;
    const ready = await waitForFrame(video, this.device.timeouts.frame);
    if (!ready) {
      this.device.ensureUsable();
      throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    }
    this.device.ensureUsable();
    const size = this.device.trackSize();
    const width = size.width > 0 ? size.width : video.videoWidth;
    const height = size.height > 0 ? size.height : video.videoHeight;
    if (width <= 0 || height <= 0) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
    let surface = this.surface;
    if (surface === undefined) {
      const document = browser().document;
      if (document === undefined) throw cameraError("ERR_CAMERA_NOT_AVAILABLE");
      const canvas = document.createElement("canvas") as WebCanvas;
      const context = canvas.getContext("2d", { willReadFrequently: true });
      if (context === null) throw cameraError("ERR_CAMERA_BACKEND");
      surface = { canvas, context };
      this.surface = surface;
    }
    const { canvas, context } = surface;
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    try {
      context.drawImage(video, 0, 0, width, height);
    } catch {
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    let data: Uint8Array;
    try {
      data = new Uint8Array(context.getImageData(0, 0, width, height).data);
    } catch {
      throw cameraError("ERR_CAMERA_BACKEND");
    }
    return { data, resolution: { width, height }, orientation: this.device.orientation() };
  }

  async close(): Promise<void> {
    if (this.closed) throw cameraError("ERR_CAMERA_ALREADY_RESOLVED");
    this.closed = true;
    this.surface = undefined;
  }
}

class WebRecording implements RecordingSessionBackend {
  private readonly device: WebDevice;
  private readonly recorder: WebMediaRecorder;
  private readonly mime: string;
  private readonly resolution: Resolution;
  private readonly audioTracks: WebTrack[];
  private readonly chunks: WebBlob[] = [];
  private readonly stoppedPromise: Promise<void>;
  private signalStop: () => void = () => {};
  private resolved = false;
  private interrupted = false;
  private failed = false;
  private cleaned = false;
  private readonly onData = (event: { data: WebBlob }): void => {
    if (event?.data !== undefined && event.data !== null) this.chunks.push(event.data);
  };
  private readonly onStop = (): void => {
    this.signalStop();
  };
  private readonly onError = (): void => {
    this.failed = true;
    this.signalStop();
  };
  private readonly onAudioEnded = (): void => {
    this.interrupt();
  };

  constructor(
    device: WebDevice,
    recorder: WebMediaRecorder,
    mime: string,
    resolution: Resolution,
    audioTracks: WebTrack[],
  ) {
    this.device = device;
    this.recorder = recorder;
    this.mime = mime;
    this.resolution = resolution;
    this.audioTracks = audioTracks;
    this.stoppedPromise = new Promise<void>((resolve) => {
      this.signalStop = resolve;
    });
    recorder.ondataavailable = this.onData;
    recorder.onstop = this.onStop;
    recorder.onerror = this.onError;
    for (const track of audioTracks) {
      track.addEventListener?.("ended", this.onAudioEnded);
      track.addEventListener?.("mute", this.onAudioEnded);
    }
  }

  start(): void {
    try {
      this.recorder.start();
    } catch (error) {
      this.cleanup();
      if (mediaErrorName(error) === "NotSupportedError") throw cameraError("ERR_CAMERA_FORMAT_UNSUPPORTED");
      throw cameraError("ERR_CAMERA_BACKEND");
    }
  }

  orientation(): Orientation {
    return this.device.orientation();
  }

  interrupt(): void {
    if (this.cleaned) return;
    this.interrupted = true;
    this.stopQuietly();
    this.stopAudio();
  }

  private cleanup(): void {
    if (this.cleaned) return;
    this.cleaned = true;
    this.stopQuietly();
    this.recorder.ondataavailable = null;
    this.recorder.onstop = null;
    this.recorder.onerror = null;
    this.stopAudio();
    this.device.clearRecording(this);
    this.device.releaseOrientationLock();
  }

  async stop(): Promise<Recording> {
    if (this.resolved) throw cameraError("ERR_CAMERA_ALREADY_RESOLVED");
    this.resolved = true;
    try {
      if (this.interrupted) throw cameraError("ERR_CAMERA_INTERRUPTED");
      if (this.failed) throw cameraError("ERR_CAMERA_BACKEND");
      this.stopRecorder();
      try {
        await withTimeout(this.stoppedPromise, this.device.timeouts.stop);
      } catch {
        throw cameraError("ERR_CAMERA_BACKEND");
      }
      if (this.interrupted) throw cameraError("ERR_CAMERA_INTERRUPTED");
      if (this.failed) throw cameraError("ERR_CAMERA_BACKEND");
      const parts: Uint8Array[] = [];
      for (const chunk of this.chunks) {
        try {
          parts.push(new Uint8Array(await chunk.arrayBuffer()));
        } catch {
          throw cameraError("ERR_CAMERA_BACKEND");
        }
      }
      return { data: concatBytes(parts), mime: this.mime, resolution: this.resolution };
    } finally {
      this.cleanup();
    }
  }

  async cancel(): Promise<void> {
    if (this.resolved) throw cameraError("ERR_CAMERA_ALREADY_RESOLVED");
    this.resolved = true;
    this.cleanup();
  }

  private stopRecorder(): void {
    if (this.recorder.state === "inactive") return;
    try {
      this.recorder.stop();
    } catch (error) {
      if (mediaErrorName(error) !== "InvalidStateError") throw cameraError("ERR_CAMERA_BACKEND");
    }
  }

  private stopQuietly(): void {
    if (this.recorder.state === "inactive") return;
    try {
      this.recorder.stop();
    } catch {
      return;
    }
  }

  private stopAudio(): void {
    for (const track of this.audioTracks) {
      track.removeEventListener?.("ended", this.onAudioEnded);
      track.removeEventListener?.("mute", this.onAudioEnded);
      try {
        this.device.stream.removeTrack?.(track);
      } catch {}
      stopTrack(track);
    }
    this.audioTracks.length = 0;
  }
}