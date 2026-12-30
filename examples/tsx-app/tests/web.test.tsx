import { expect, test } from "nsh/test";
import { Camera, webBackend, type WebBackendOptions } from "nsh-camera";

interface FakeBlob {
  readonly type: string;
  readonly size: number;
  arrayBuffer(): Promise<ArrayBuffer>;
}

function toArrayBuffer(data: Uint8Array): ArrayBuffer {
  const buffer = new ArrayBuffer(data.byteLength);
  new Uint8Array(buffer).set(data);
  return buffer;
}

function blob(type: string, bytes: number[] | Uint8Array): FakeBlob {
  const data = Uint8Array.from(bytes);
  return { type, size: data.length, arrayBuffer: async () => toArrayBuffer(data) };
}

function namedError(name: string, extra: Record<string, unknown> = {}): Error {
  return Object.assign(new Error(name), { name }, extra);
}

function exact(value: unknown): number | undefined {
  if (typeof value === "object" && value !== null) {
    const result = (value as { exact?: unknown }).exact;
    if (typeof result === "number") return result;
  }
  return undefined;
}

function sleep(ms: number): Promise<void> {
  return new Promise<void>((resolve) => {
    setTimeout(resolve, ms);
  });
}

function backend(timeouts?: WebBackendOptions["timeouts"]) {
  return webBackend({ timeouts: { ask: 50, frame: 50, stop: 50, play: 50, encode: 50, ...(timeouts ?? {}) } });
}

async function codeOf(operation: Promise<unknown>): Promise<string> {
  try {
    await operation;
    return "ok";
  } catch (error) {
    return (error as { code?: string }).code ?? "none";
  }
}

async function withGlobals(globals: Record<string, unknown>, run: () => Promise<void>): Promise<void> {
  const target = globalThis as unknown as Record<string, unknown>;
  const before = Object.keys(globals).map((key) => [key, target[key]] as const);
  Object.assign(target, globals);
  try {
    await run();
  } finally {
    for (const [key, value] of before) {
      if (value === undefined) delete target[key];
      else target[key] = value;
    }
  }
}

class FakeTrack {
  kind: string;
  readyState = "live";
  settings: { width?: number; height?: number; frameRate?: number; deviceId?: string };
  capabilities: { facingMode?: string | string[] } = {};
  stops = 0;
  applyCalls: Array<Record<string, unknown>> = [];
  constraintsError: unknown = null;
  ignoreConstraints = false;
  listeners: Record<string, Array<() => void>> = {};

  constructor(kind: string, settings: { width?: number; height?: number; frameRate?: number; deviceId?: string } = {}) {
    this.kind = kind;
    this.settings = { ...settings };
  }

  stop(): void {
    this.stops += 1;
    this.readyState = "ended";
  }

  getSettings() {
    return { ...this.settings };
  }

  getCapabilities() {
    return this.capabilities;
  }

  async applyConstraints(constraints: Record<string, unknown>): Promise<void> {
    this.applyCalls.push(constraints);
    if (this.constraintsError !== null) throw this.constraintsError;
    if (this.ignoreConstraints) return;
    const width = exact(constraints.width);
    const height = exact(constraints.height);
    const frameRate = exact(constraints.frameRate);
    if (width !== undefined) this.settings.width = width;
    if (height !== undefined) this.settings.height = height;
    if (frameRate !== undefined) this.settings.frameRate = frameRate;
  }

  addEventListener(type: string, listener: () => void): void {
    const list = this.listeners[type] ?? [];
    list.push(listener);
    this.listeners[type] = list;
  }

  removeEventListener(type: string, listener: () => void): void {
    this.listeners[type] = (this.listeners[type] ?? []).filter((entry) => entry !== listener);
  }

  emit(type: string): void {
    for (const listener of [...(this.listeners[type] ?? [])]) listener();
  }
}

class FakeStream {
  tracks: FakeTrack[];

  constructor(tracks: FakeTrack[]) {
    this.tracks = tracks;
  }

  getTracks(): FakeTrack[] {
    return [...this.tracks];
  }

  getVideoTracks(): FakeTrack[] {
    return this.tracks.filter((track) => track.kind === "video");
  }

  getAudioTracks(): FakeTrack[] {
    return this.tracks.filter((track) => track.kind === "audio");
  }

  addTrack(track: FakeTrack): void {
    this.tracks.push(track);
  }

  removeTrack(track: FakeTrack): void {
    this.tracks = this.tracks.filter((entry) => entry !== track);
  }
}

class FakeVideo {
  srcObject: unknown = null;
  muted = false;
  playsInline = false;
  autoplay = false;
  videoWidth = 640;
  videoHeight = 480;
  readyState = 4;
  playCalls = 0;
  playError: unknown = null;
  playHangs = false;
  frameCallbacks: Array<() => void> = [];
  requestVideoFrameCallback: ((callback: () => void) => number) | undefined = undefined;
  style: Record<string, string> = {};
  attributes: Record<string, string> = {};
  removed = 0;
  paused = 0;

  play(): Promise<void> {
    this.playCalls += 1;
    if (this.playError !== null) return Promise.reject(this.playError);
    if (this.playHangs) return new Promise<void>(() => {});
    return Promise.resolve();
  }

  pause(): void {
    this.paused += 1;
  }

  setAttribute(name: string, value: string): void {
    this.attributes[name] = value;
  }

  remove(): void {
    this.removed += 1;
  }
}

class FakeContext {
  canvas: FakeCanvas;
  draws: Array<{ image: unknown; args: number[] }> = [];
  imageData = new Uint8ClampedArray(0);
  throwDraw = false;
  throwRead = false;

  constructor(canvas: FakeCanvas) {
    this.canvas = canvas;
  }

  drawImage(image: unknown, ...args: number[]): void {
    if (this.throwDraw) throw new Error("draw failed");
    this.draws.push({ image, args });
    const length = this.canvas.width * this.canvas.height * 4;
    const data = new Uint8ClampedArray(length);
    for (let index = 0; index < length; index += 1) data[index] = (index * 7) % 256;
    this.imageData = data;
  }

  getImageData(): { data: Uint8ClampedArray } {
    if (this.throwRead) throw new Error("read failed");
    return { data: this.imageData };
  }
}

class FakeCanvas {
  width = 0;
  height = 0;
  context: FakeContext | null;
  blobType: string | null = null;
  blob: FakeBlob | null | undefined = undefined;
  toBlobCalls: Array<string | undefined> = [];
  hangToBlob = false;
  throwToBlob: unknown = null;

  constructor(contextNull = false) {
    this.context = contextNull ? null : new FakeContext(this);
  }

  getContext(type: string): FakeContext | null {
    if (type !== "2d") return null;
    return this.context;
  }

  toBlob(callback: (blob: FakeBlob | null) => void, type?: string): void {
    this.toBlobCalls.push(type);
    if (this.throwToBlob !== null) throw this.throwToBlob;
    if (this.hangToBlob) return;
    if (this.blob !== undefined) {
      callback(this.blob);
      return;
    }
    const actual = this.blobType ?? type ?? "image/png";
    callback(blob(actual, [1, 2, 3, 4]));
  }
}

class FakeDocument {
  videos: FakeVideo[] = [];
  canvases: FakeCanvas[] = [];
  videoFactory: () => FakeVideo = () => new FakeVideo();
  canvasFactory: () => FakeCanvas = () => new FakeCanvas();
  appended: unknown[] = [];
  body = {
    appendChild: (node: unknown): void => {
      this.appended.push(node);
    },
    removeChild: (node: unknown): void => {
      this.appended = this.appended.filter((entry) => entry !== node);
    },
  };

  createElement(tag: "video" | "canvas"): FakeVideo | FakeCanvas {
    if (tag === "video") {
      const video = this.videoFactory();
      this.videos.push(video);
      return video;
    }
    const canvas = this.canvasFactory();
    this.canvases.push(canvas);
    return canvas;
  }
}

interface DeviceInfo {
  deviceId: string;
  kind: string;
  label: string;
}

function fakeMediaDevices(spec: {
  getUserMedia?: (constraints: Record<string, unknown>) => Promise<FakeStream>;
  enumerateDevices?: () => Promise<DeviceInfo[]>;
  withoutEnumerate?: boolean;
}) {
  const calls: Array<Record<string, unknown>> = [];
  const mediaDevices: Record<string, unknown> = {
    getUserMedia: async (constraints: Record<string, unknown>) => {
      calls.push(constraints);
      if (spec.getUserMedia === undefined) return new FakeStream([new FakeTrack("video", { width: 640, height: 480 })]);
      return spec.getUserMedia(constraints);
    },
  };
  if (!spec.withoutEnumerate) {
    mediaDevices.enumerateDevices =
      spec.enumerateDevices ??
      (async () => [
        { deviceId: "cam-1", kind: "videoinput", label: "Back camera" },
        { deviceId: "mic-1", kind: "audioinput", label: "Microphone" },
      ]);
  }
  return { mediaDevices, calls };
}

function fakePermissions(state: unknown) {
  const names: string[] = [];
  return {
    permissions: {
      query: async (descriptor: { name: string }) => {
        names.push(descriptor.name);
        return { state };
      },
    },
    names: () => names,
  };
}

interface RecorderConfig {
  supported?: string[];
  resolveMime?: (requested: string | undefined) => string;
  constructError?: (requested: string | undefined) => Error | null;
  startError?: unknown;
  stopThrows?: unknown;
  stopSilent?: boolean;
  stopErrorEvent?: boolean;
  chunks?: FakeBlob[];
  withoutIsTypeSupported?: boolean;
}

class FakeRecorderImpl {
  readonly stream: FakeStream;
  readonly requested: string | undefined;
  readonly mimeType: string;
  state = "inactive";
  ondataavailable: ((event: { data: FakeBlob }) => void) | null = null;
  onstop: ((event?: unknown) => void) | null = null;
  onerror: ((event?: unknown) => void) | null = null;
  startCalls = 0;
  stopCalls = 0;
  private readonly config: RecorderConfig;

  constructor(stream: FakeStream, requested: string | undefined, config: RecorderConfig) {
    this.stream = stream;
    this.requested = requested;
    this.config = config;
    this.mimeType = config.resolveMime?.(requested) ?? requested ?? "video/webm";
  }

  start(): void {
    this.startCalls += 1;
    if (this.config.startError !== undefined) throw this.config.startError;
    this.state = "recording";
  }

  stop(): void {
    this.stopCalls += 1;
    if (this.config.stopThrows !== undefined) throw this.config.stopThrows;
    this.state = "inactive";
    if (this.config.stopSilent === true) return;
    const chunks = this.config.chunks ?? [blob(this.mimeType, [1, 2, 3])];
    setTimeout(() => {
      if (this.config.stopErrorEvent === true) {
        this.onerror?.({});
        return;
      }
      for (const chunk of chunks) this.ondataavailable?.({ data: chunk });
      this.onstop?.();
    }, 0);
  }
}

function recorderFactory(config: RecorderConfig = {}) {
  const instances: FakeRecorderImpl[] = [];
  const probed: string[] = [];
  const ctor = function (stream: FakeStream, options?: { mimeType?: string }): FakeRecorderImpl {
    const error = config.constructError?.(options?.mimeType) ?? null;
    if (error !== null) throw error;
    const instance = new FakeRecorderImpl(stream, options?.mimeType, config);
    instances.push(instance);
    return instance;
  };
  const holder = ctor as unknown as { isTypeSupported?: (type: string) => boolean };
  if (config.withoutIsTypeSupported !== true) {
    holder.isTypeSupported = (type: string): boolean => {
      probed.push(type);
      return config.supported === undefined ? true : config.supported.includes(type);
    };
  }
  return { ctor: ctor as unknown as Record<string, unknown>, instances, probed };
}

function imageCaptureFactory(result: { blob?: FakeBlob; error?: unknown }) {
  const calls: Array<{ imageWidth?: number; imageHeight?: number } | undefined> = [];
  class FakeCapture {
    track: unknown;
    constructor(track: unknown) {
      this.track = track;
    }
    async takePhoto(settings?: { imageWidth?: number; imageHeight?: number }): Promise<FakeBlob> {
      calls.push(settings);
      if (result.error !== undefined) throw result.error;
      return result.blob ?? blob("image/jpeg", [9, 8, 7]);
    }
  }
  return { ctor: FakeCapture as unknown as Record<string, unknown>, calls };
}

function imageBitmapFactory(width: number, height: number) {
  let closes = 0;
  const factory = async (_source: FakeBlob) => ({
    width,
    height,
    close: () => {
      closes += 1;
    },
  });
  return { factory: factory as unknown as Record<string, unknown>, closes: () => closes };
}

test("permission maps the Permissions API states and falls back to not-determined", async () => {
  const camera = new Camera({ backend: backend() });
  for (const [state, expected] of [
    ["granted", "granted"],
    ["denied", "denied"],
    ["prompt", "not-determined"],
    ["unknown", "not-determined"],
  ] as const) {
    const permissions = fakePermissions(state);
    await withGlobals({ navigator: { permissions: permissions.permissions } }, async () => {
      expect(await camera.permission()).toBe(expected);
    });
    expect(permissions.names()).toEqual(["camera"]);
  }
  await withGlobals(
    {
      navigator: {
        permissions: {
          query: async () => {
            throw new TypeError("not queryable");
          },
        },
      },
    },
    async () => {
      expect(await camera.permission()).toBe("not-determined");
    },
  );
  await withGlobals({ navigator: {} }, async () => {
    expect(await camera.permission()).toBe("not-determined");
  });
});

test("requestPermission grants and stops every track", async () => {
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const permissions = fakePermissions("prompt");
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices, permissions: permissions.permissions } },
    async () => {
      expect(await camera.requestPermission()).toBe("granted");
    },
  );
  expect(media.calls).toEqual([{ video: true }]);
  expect(track.stops).toBe(1);
});

test("requestPermission maps denial, missing devices and missing cameras", async () => {
  const cases: Array<[unknown, string]> = [
    [namedError("NotAllowedError"), "ERR_CAMERA_PERMISSION_DENIED"],
    [namedError("SecurityError"), "ERR_CAMERA_PERMISSION_DENIED"],
    [namedError("NotFoundError"), "ERR_CAMERA_NOT_AVAILABLE"],
    [namedError("NotReadableError"), "ERR_CAMERA_DEVICE_BUSY"],
    [new Error("boom"), "ERR_CAMERA_BACKEND"],
  ];
  for (const [error, code] of cases) {
    const media = fakeMediaDevices({ getUserMedia: async () => Promise.reject(error) });
    const permissions = fakePermissions("prompt");
    const camera = new Camera({ backend: backend() });
    await withGlobals(
      { navigator: { mediaDevices: media.mediaDevices, permissions: permissions.permissions } },
      async () => {
        await expect(camera.requestPermission()).rejects.toMatchObject({ code });
      },
    );
  }
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: {} }, async () => {
    await expect(camera.requestPermission()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });
});

test("requestPermission waits a bounded time and releases a late stream", async () => {
  let release: (stream: FakeStream) => void = () => {};
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({
    getUserMedia: () =>
      new Promise<FakeStream>((resolve) => {
        release = resolve;
      }),
  });
  const permissions = fakePermissions("prompt");
  const camera = new Camera({ backend: backend({ ask: 10 }) });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices, permissions: permissions.permissions } },
    async () => {
      expect(await camera.requestPermission()).toBe("not-determined");
    },
  );
  release(new FakeStream([track]));
  await sleep(10);
  expect(track.stops).toBe(1);
});

test("requestPermission after a denied query reports permanently denied without asking", async () => {
  const media = fakeMediaDevices({});
  const permissions = fakePermissions("denied");
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices, permissions: permissions.permissions } },
    async () => {
      await expect(camera.requestPermission()).rejects.toMatchObject({
        code: "ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED",
      });
    },
  );
  expect(media.calls).toEqual([]);
});

test("devices filters video inputs, names blank labels and reads positions", async () => {
  const camera = new Camera({ backend: backend() });
  const media = fakeMediaDevices({
    enumerateDevices: async () => [
      { deviceId: "back-1", kind: "videoinput", label: "Back Camera" },
      { deviceId: "cam-2", kind: "videoinput", label: "" },
      { deviceId: "usb-1", kind: "videoinput", label: "USB Camera" },
      { deviceId: "", kind: "videoinput", label: "hidden" },
      { deviceId: "mic-1", kind: "audioinput", label: "Microphone" },
    ],
  });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices } }, async () => {
    expect(await camera.devices()).toEqual([
      { id: "back-1", name: "Back Camera", position: "back" },
      { id: "cam-2", name: "Camera 2", position: "front" },
      { id: "usb-1", name: "USB Camera", position: "external" },
    ]);
  });

  const empty = fakeMediaDevices({ enumerateDevices: async () => [] });
  await withGlobals({ navigator: { mediaDevices: empty.mediaDevices } }, async () => {
    expect(await camera.devices()).toEqual([]);
  });

  const noEnumerate = fakeMediaDevices({ withoutEnumerate: true });
  await withGlobals({ navigator: { mediaDevices: noEnumerate.mediaDevices } }, async () => {
    await expect(camera.devices()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });

  const refusing = fakeMediaDevices({
    enumerateDevices: async () => {
      throw namedError("SecurityError");
    },
  });
  await withGlobals({ navigator: { mediaDevices: refusing.mediaDevices } }, async () => {
    await expect(camera.devices()).rejects.toMatchObject({ code: "ERR_CAMERA_PERMISSION_DENIED" });
  });

  const broken = fakeMediaDevices({
    enumerateDevices: async () => {
      throw new Error("boom");
    },
  });
  await withGlobals({ navigator: { mediaDevices: broken.mediaDevices } }, async () => {
    await expect(camera.devices()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
  });

  await withGlobals({ navigator: {} }, async () => {
    await expect(camera.devices()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });
});

test("devices learns the facing mode once a camera is open", async () => {
  const track = new FakeTrack("video", { width: 640, height: 480 });
  track.capabilities = { facingMode: ["environment"] };
  const doc = new FakeDocument();
  const media = fakeMediaDevices({
    getUserMedia: async () => new FakeStream([track]),
    enumerateDevices: async () => [{ deviceId: "cam-1", kind: "videoinput", label: "FaceTime HD Camera" }],
  });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    expect(await camera.devices()).toEqual([{ id: "cam-1", name: "FaceTime HD Camera", position: "front" }]);
    const device = await camera.open("cam-1");
    expect(await camera.devices()).toEqual([{ id: "cam-1", name: "FaceTime HD Camera", position: "back" }]);
    await device.close();
  });
});

test("an empty facing mode keeps the position read from the label", async () => {
  const track = new FakeTrack("video", { width: 640, height: 480 });
  track.capabilities = { facingMode: [] };
  const media = fakeMediaDevices({
    getUserMedia: async () => new FakeStream([track]),
    enumerateDevices: async () => [{ deviceId: "cam-1", kind: "videoinput", label: "FaceTime HD Camera" }],
  });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: new FakeDocument() }, async () => {
    const device = await camera.open("cam-1");
    expect(await camera.devices()).toEqual([{ id: "cam-1", name: "FaceTime HD Camera", position: "front" }]);
    await device.close();
  });
});

test("open asks for the exact device id and checks its state", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const stream = new FakeStream([track]);
  const media = fakeMediaDevices({ getUserMedia: async () => stream });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    await expect(camera.open("")).rejects.toMatchObject({ code: "ERR_CAMERA_INVALID_ARGUMENT" });
    const device = await camera.open("back-1");
    expect(media.calls).toEqual([{ video: { deviceId: { exact: "back-1" } }, audio: false }]);
    const video = doc.videos[0];
    expect(video.muted).toBe(true);
    expect(video.playsInline).toBe(true);
    expect(video.autoplay).toBe(true);
    expect(video.srcObject).toBe(stream);
    expect(video.playCalls).toBe(1);
    expect(video.attributes.playsinline).toBe("");
    expect(doc.appended).toEqual([video]);
    await device.close();
    expect(track.stops).toBe(1);
    expect(video.srcObject).toBe(null);
    expect(video.paused).toBe(1);
    expect(video.removed).toBe(1);
    expect(doc.appended).toEqual([]);
    await expect(device.close()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
    await expect(device.startPreview()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
    await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
  });
});

test("open maps getUserMedia failures to camera codes", async () => {
  const cases: Array<[unknown, string]> = [
    [namedError("NotAllowedError"), "ERR_CAMERA_PERMISSION_DENIED"],
    [namedError("NotFoundError"), "ERR_CAMERA_NOT_AVAILABLE"],
    [namedError("NotReadableError"), "ERR_CAMERA_DEVICE_BUSY"],
    [namedError("OverconstrainedError", { constraint: "deviceId" }), "ERR_CAMERA_NOT_AVAILABLE"],
    [new Error("boom"), "ERR_CAMERA_BACKEND"],
  ];
  for (const [error, code] of cases) {
    const doc = new FakeDocument();
    const media = fakeMediaDevices({ getUserMedia: async () => Promise.reject(error) });
    const camera = new Camera({ backend: backend() });
    await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
      await expect(camera.open("cam-1")).rejects.toMatchObject({ code });
    });
  }
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: {} }, async () => {
    await expect(camera.open("cam-1")).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([new FakeTrack("video")]) });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices } }, async () => {
    await expect(camera.open("cam-1")).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });
});

test("open releases the stream when the video cannot play", async () => {
  for (const configure of [
    (video: FakeVideo) => {
      video.playError = namedError("NotAllowedError");
    },
    (video: FakeVideo) => {
      video.playHangs = true;
    },
  ]) {
    const doc = new FakeDocument();
    const track = new FakeTrack("video", { width: 640, height: 480 });
    const stream = new FakeStream([track]);
    const media = fakeMediaDevices({ getUserMedia: async () => stream });
    const camera = new Camera({ backend: backend({ play: 15 }) });
    const video = new FakeVideo();
    configure(video);
    doc.videoFactory = () => video;
    await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
      await expect(camera.open("cam-1")).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
    });
    expect(track.stops).toBe(1);
    expect(video.srcObject).toBe(null);
    expect(video.paused).toBe(1);
    expect(video.removed).toBe(1);
  }
});

test("open maps an OverconstrainedError to format unsupported when it is not about deviceId", async () => {
  const doc = new FakeDocument();
  const error = namedError("OverconstrainedError", { constraint: "width" });
  const media = fakeMediaDevices({ getUserMedia: async () => Promise.reject(error) });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    await expect(camera.open("cam-1")).rejects.toMatchObject({ code: "ERR_CAMERA_FORMAT_UNSUPPORTED" });
  });
});

test("capturePhoto uses the canvas fallback for each supported photo format", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    const jpeg = await device.capturePhoto();
    expect(jpeg.mime).toBe("image/jpeg");
    expect(jpeg.resolution).toEqual({ width: 640, height: 480 });
    expect(Array.from(jpeg.data)).toEqual([1, 2, 3, 4]);
    expect(jpeg.orientation).toBe("portrait-up");
    const canvas = doc.canvases[0];
    expect(canvas.width).toBe(640);
    expect(canvas.height).toBe(480);
    expect(canvas.toBlobCalls).toEqual(["image/jpeg"]);
    expect(canvas.context?.draws[0]?.args).toEqual([0, 0, 640, 480]);
    expect(canvas.context?.draws[0]?.image).toBe(doc.videos[0]);
    const png = await device.capturePhoto({ mime: "image/png" });
    expect(png.mime).toBe("image/png");
    const webp = await device.capturePhoto({ mime: "image/webp" });
    expect(webp.mime).toBe("image/webp");
    await device.close();
  });
});

test("capturePhoto rejects unsupported photo formats and bad encodes", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const camera = new Camera({ backend: backend({ encode: 15 }) });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    for (const mime of ["image/heic", "image/heif", "image/gif", "image/bmp"]) {
      await expect(device.capturePhoto({ mime })).rejects.toMatchObject({ code: "ERR_CAMERA_FORMAT_UNSUPPORTED" });
    }
    expect(doc.canvases.length).toBe(0);
    await expect(device.capturePhoto({ mime: "" })).rejects.toMatchObject({ code: "ERR_CAMERA_INVALID_ARGUMENT" });

    doc.canvasFactory = () => {
      const canvas = new FakeCanvas();
      canvas.blobType = "image/png";
      return canvas;
    };
    await expect(device.capturePhoto({ mime: "image/jpeg" })).rejects.toMatchObject({
      code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
    });

    doc.canvasFactory = () => {
      const canvas = new FakeCanvas();
      canvas.blob = null;
      return canvas;
    };
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_FORMAT_UNSUPPORTED" });

    doc.canvasFactory = () => new FakeCanvas(true);
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });

    doc.canvasFactory = () => {
      const canvas = new FakeCanvas();
      canvas.hangToBlob = true;
      return canvas;
    };
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });

    doc.canvasFactory = () => {
      const canvas = new FakeCanvas();
      canvas.throwToBlob = new Error("boom");
      return canvas;
    };
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
    await device.close();
  });
});

test("capturePhoto applies exact constraints for a requested resolution", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    const photo = await device.capturePhoto({ resolution: { width: 320, height: 240 } });
    expect(photo.resolution).toEqual({ width: 320, height: 240 });
    expect(track.applyCalls).toEqual([{ width: { exact: 320 }, height: { exact: 240 } }]);
    expect(doc.canvases[0].width).toBe(320);
    expect(doc.canvases[0].height).toBe(240);
    expect(doc.canvases[0].context?.draws[0]?.args).toEqual([0, 0, 320, 240]);

    track.constraintsError = namedError("OverconstrainedError", { constraint: "width" });
    await expect(device.capturePhoto({ resolution: { width: 320, height: 240 } })).rejects.toMatchObject({
      code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
    });

    track.constraintsError = null;
    track.ignoreConstraints = true;
    await expect(device.capturePhoto({ resolution: { width: 640, height: 480 } })).rejects.toMatchObject({
      code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
    });
    await expect(device.capturePhoto({ resolution: { width: 0, height: 240 } })).rejects.toMatchObject({
      code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
    });
    await device.close();
  });
});

test("capturePhoto prefers ImageCapture for JPEG and falls back to canvas", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const capture = imageCaptureFactory({ blob: blob("image/jpeg", [9, 9, 9]) });
  const bitmap = imageBitmapFactory(4032, 3024);
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    {
      navigator: { mediaDevices: media.mediaDevices },
      document: doc,
      ImageCapture: capture.ctor,
      createImageBitmap: bitmap.factory,
    },
    async () => {
      const device = await camera.open("cam-1");
      const photo = await device.capturePhoto();
      expect(photo.mime).toBe("image/jpeg");
      expect(photo.resolution).toEqual({ width: 4032, height: 3024 });
      expect(Array.from(photo.data)).toEqual([9, 9, 9]);
      expect(capture.calls.length).toBe(1);
      expect(doc.canvases.length).toBe(0);
      expect(bitmap.closes()).toBe(1);
      await device.capturePhoto({ resolution: { width: 320, height: 240 } });
      expect(capture.calls.length).toBe(1);
      expect(doc.canvases.length).toBe(1);
      await device.close();
    },
  );

  const doc2 = new FakeDocument();
  const track2 = new FakeTrack("video", { width: 640, height: 480 });
  const media2 = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track2]) });
  const camera2 = new Camera({ backend: backend() });
  const failing = imageCaptureFactory({ error: namedError("NotSupportedError") });
  await withGlobals(
    { navigator: { mediaDevices: media2.mediaDevices }, document: doc2, ImageCapture: failing.ctor },
    async () => {
      const device = await camera2.open("cam-1");
      const photo = await device.capturePhoto();
      expect(photo.mime).toBe("image/jpeg");
      expect(doc2.canvases.length).toBe(1);
      await device.close();
    },
  );

  const doc3 = new FakeDocument();
  const track3 = new FakeTrack("video", { width: 640, height: 480 });
  const media3 = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track3]) });
  const camera3 = new Camera({ backend: backend() });
  const pngCapture = imageCaptureFactory({ blob: blob("image/png", [1, 2]) });
  await withGlobals(
    { navigator: { mediaDevices: media3.mediaDevices }, document: doc3, ImageCapture: pngCapture.ctor },
    async () => {
      const device = await camera3.open("cam-1");
      const photo = await device.capturePhoto();
      expect(photo.mime).toBe("image/jpeg");
      expect(doc3.canvases.length).toBe(1);
      await device.close();
    },
  );

  const doc4 = new FakeDocument();
  const track4 = new FakeTrack("video", { width: 640, height: 480 });
  const media4 = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track4]) });
  const camera4 = new Camera({ backend: backend() });
  const plainCapture = imageCaptureFactory({});
  await withGlobals(
    { navigator: { mediaDevices: media4.mediaDevices }, document: doc4, ImageCapture: plainCapture.ctor },
    async () => {
      const device = await camera4.open("cam-1");
      const photo = await device.capturePhoto();
      expect(photo.resolution).toEqual({ width: 640, height: 480 });
      expect(Array.from(photo.data)).toEqual([9, 8, 7]);
      await device.close();
    },
  );
});

test("capturePhoto reports device interruptions", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    track.emit("mute");
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
    track.emit("unmute");
    expect((await device.capturePhoto()).mime).toBe("image/jpeg");
    track.emit("ended");
    await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await device.close();
  });
});

test("preview waits for a frame callback and returns RGBA bytes", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 64, height: 36 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const video = new FakeVideo();
  video.videoWidth = 64;
  video.videoHeight = 36;
  video.requestVideoFrameCallback = (callback: () => void): number => {
    video.frameCallbacks.push(callback);
    return 1;
  };
  doc.videoFactory = () => video;
  const screen = { orientation: { type: "landscape-primary", angle: 90 } };
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc, screen }, async () => {
    const device = await camera.open("cam-1");
    const preview = await device.startPreview();
    const pending = preview.nextFrame();
    expect(video.frameCallbacks.length).toBe(1);
    video.frameCallbacks.shift()?.();
    const frame = await pending;
    expect(frame.resolution).toEqual({ width: 64, height: 36 });
    expect(frame.orientation).toBe("landscape-left");
    expect(frame.data.length).toBe(64 * 36 * 4);
    expect(frame.data[0]).toBe(0);
    expect(frame.data[1]).toBe(7);
    expect(frame.data instanceof Uint8Array).toBe(true);
    const canvas = doc.canvases[0];
    expect(canvas.width).toBe(64);
    expect(canvas.height).toBe(36);
    expect(canvas.context?.draws[0]?.args).toEqual([0, 0, 64, 36]);
    track.settings = { width: 32, height: 18 };
    const secondPending = preview.nextFrame();
    video.frameCallbacks.shift()?.();
    const second = await secondPending;
    expect(second.resolution).toEqual({ width: 32, height: 18 });
    expect(second.data.length).toBe(32 * 18 * 4);
    expect(canvas.width).toBe(32);
    expect(canvas.height).toBe(18);
    await preview.close();
    await expect(preview.close()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
    await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
    await device.close();
  });
});

test("preview falls back without a frame callback and bounds an empty wait", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 32, height: 18 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const camera = new Camera({ backend: backend({ frame: 15 }) });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    const preview = await device.startPreview();
    const frame = await preview.nextFrame();
    expect(frame.resolution).toEqual({ width: 32, height: 18 });
    expect(frame.data.length).toBe(32 * 18 * 4);
    await preview.close();
    await device.close();
  });

  const emptyDoc = new FakeDocument();
  const emptyVideo = new FakeVideo();
  emptyVideo.readyState = 0;
  emptyVideo.videoWidth = 0;
  emptyVideo.videoHeight = 0;
  const emptyTrack = new FakeTrack("video", { width: 32, height: 18 });
  const emptyMedia = fakeMediaDevices({ getUserMedia: async () => new FakeStream([emptyTrack]) });
  emptyDoc.videoFactory = () => emptyVideo;
  const emptyCamera = new Camera({ backend: backend({ frame: 15 }) });
  await withGlobals({ navigator: { mediaDevices: emptyMedia.mediaDevices }, document: emptyDoc }, async () => {
    const device = await emptyCamera.open("cam-1");
    const preview = await device.startPreview();
    await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await device.close();
  });
});

test("preview waits a bounded time for a frame callback and then draws the current frame", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 20, height: 10 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const video = new FakeVideo();
  video.videoWidth = 20;
  video.videoHeight = 10;
  video.requestVideoFrameCallback = () => 1;
  doc.videoFactory = () => video;
  const camera = new Camera({ backend: backend({ frame: 15 }) });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    const preview = await device.startPreview();
    const frame = await preview.nextFrame();
    expect(frame.resolution).toEqual({ width: 20, height: 10 });
    await device.close();
  });

  const emptyDoc = new FakeDocument();
  const emptyVideo = new FakeVideo();
  emptyVideo.readyState = 0;
  emptyVideo.videoWidth = 0;
  emptyVideo.videoHeight = 0;
  emptyVideo.requestVideoFrameCallback = () => 1;
  const emptyTrack = new FakeTrack("video", { width: 20, height: 10 });
  const emptyMedia = fakeMediaDevices({ getUserMedia: async () => new FakeStream([emptyTrack]) });
  emptyDoc.videoFactory = () => emptyVideo;
  const emptyCamera = new Camera({ backend: backend({ frame: 15 }) });
  await withGlobals({ navigator: { mediaDevices: emptyMedia.mediaDevices }, document: emptyDoc }, async () => {
    const device = await emptyCamera.open("cam-1");
    const preview = await device.startPreview();
    await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await device.close();
  });
});

test("preview maps closed devices and interruptions", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 20, height: 10 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc }, async () => {
    const device = await camera.open("cam-1");
    const preview = await device.startPreview();
    track.emit("mute");
    await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
    track.emit("unmute");
    expect((await preview.nextFrame()).data.length).toBe(20 * 10 * 4);
    track.emit("ended");
    await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await device.close();
    await expect(preview.close()).resolves.toBe(undefined);
  });

  const doc2 = new FakeDocument();
  const track2 = new FakeTrack("video", { width: 20, height: 10 });
  const media2 = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track2]) });
  const camera2 = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media2.mediaDevices }, document: doc2 }, async () => {
    const device = await camera2.open("cam-1");
    const preview = await device.startPreview();
    await device.close();
    await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
  });
});

test("recording picks the preferred format and falls back to WebM", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const mp4 = recorderFactory({ supported: ["video/mp4", "video/webm"] });
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: mp4.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording();
      expect(mp4.instances[0].requested).toBe("video/mp4");
      expect(mp4.probed[0]).toBe("video/mp4");
      await session.stop();
      await device.close();
    },
  );

  const doc2 = new FakeDocument();
  const track2 = new FakeTrack("video", { width: 640, height: 480 });
  const media2 = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track2]) });
  const webm = recorderFactory({
    supported: ["video/webm"],
    resolveMime: () => "video/webm;codecs=vp8,opus",
  });
  const camera2 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media2.mediaDevices }, document: doc2, MediaRecorder: webm.ctor },
    async () => {
      const device = await camera2.open("cam-1");
      const session = await device.startRecording();
      expect(webm.instances[0].requested).toBe("video/webm");
      const clip = await session.stop();
      expect(clip.mime).toBe("video/webm;codecs=vp8,opus");
      await device.close();
    },
  );

  const none = recorderFactory({ supported: [] });
  const camera3 = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc2, MediaRecorder: none.ctor }, async () => {
    const device = await camera3.open("cam-1");
    await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_FORMAT_UNSUPPORTED" });
    expect(none.instances.length).toBe(0);
    await device.close();
  });

  const absent = new Camera({ backend: backend() });
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: doc2 }, async () => {
    const device = await absent.open("cam-1");
    await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await device.close();
  });
});

test("recording validates an explicit mime and handles constructor failures", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const explicit = recorderFactory({ supported: ["video/webm;codecs=vp9,opus"] });
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: explicit.ctor },
    async () => {
      const device = await camera.open("cam-1");
      await expect(device.startRecording({ mime: "video/quicktime" })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      const session = await device.startRecording({ mime: "video/webm;codecs=vp9,opus" });
      expect(explicit.instances[0].requested).toBe("video/webm;codecs=vp9,opus");
      await session.cancel();
      await device.close();
    },
  );

  const mismatched = recorderFactory({ resolveMime: () => "video/webm" });
  const camera2 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: mismatched.ctor },
    async () => {
      const device = await camera2.open("cam-1");
      await expect(device.startRecording({ mime: "video/mp4" })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      expect(mismatched.instances[0].startCalls).toBe(0);
      await device.close();
    },
  );

  const refusing = recorderFactory({
    constructError: (requested) =>
      requested === "video/mp4" ? namedError("NotSupportedError") : null,
    supported: ["video/webm"],
  });
  const camera3 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: refusing.ctor },
    async () => {
      const device = await camera3.open("cam-1");
      const session = await device.startRecording();
      expect(refusing.instances[0].requested).toBe("video/webm");
      await session.cancel();
      await device.close();
    },
  );

  const explicitRefusing = recorderFactory({
    constructError: () => namedError("NotSupportedError"),
  });
  const camera4 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: explicitRefusing.ctor },
    async () => {
      const device = await camera4.open("cam-1");
      await expect(device.startRecording({ mime: "video/mp4" })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      await device.close();
    },
  );

  const broken = recorderFactory({ constructError: () => new Error("boom") });
  const camera5 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: broken.ctor },
    async () => {
      const device = await camera5.open("cam-1");
      await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
      await device.close();
    },
  );
});

test("recording applies exact resolution and frame rate constraints", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording({ resolution: { width: 320, height: 240 }, fps: 30 });
      expect(track.applyCalls).toEqual([
        { width: { exact: 320 }, height: { exact: 240 }, frameRate: { exact: 30 } },
      ]);
      const clip = await session.stop();
      expect(clip.resolution).toEqual({ width: 320, height: 240 });

      track.constraintsError = namedError("OverconstrainedError", { constraint: "frameRate" });
      await expect(device.startRecording({ fps: 60 })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      track.constraintsError = null;
      track.ignoreConstraints = true;
      await expect(device.startRecording({ fps: 60 })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      track.ignoreConstraints = false;
      await expect(device.startRecording({ resolution: { width: 0, height: 240 } })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      await expect(device.startRecording({ mime: "" })).rejects.toMatchObject({
        code: "ERR_CAMERA_INVALID_ARGUMENT",
      });
      await expect(device.startRecording({ fps: 0 })).rejects.toMatchObject({
        code: "ERR_CAMERA_INVALID_ARGUMENT",
      });
      await device.close();
    },
  );
});

test("recording enforces one session per device and resolves once", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const recorder = recorderFactory({
    resolveMime: () => "video/webm;codecs=vp8,opus",
    chunks: [blob("video/webm", [1, 2]), blob("video/webm", [3])],
  });
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording();
      await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_IN_PROGRESS" });
      const clip = await session.stop();
      expect(Array.from(clip.data)).toEqual([1, 2, 3]);
      expect(clip.mime).toBe("video/webm;codecs=vp8,opus");
      expect(clip.resolution).toEqual({ width: 640, height: 480 });
      expect(recorder.instances.length).toBe(1);
      expect(recorder.instances[0].stopCalls).toBe(1);
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      await expect(session.cancel()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      const next = await device.startRecording();
      expect(recorder.instances.length).toBe(2);
      await next.cancel();
      await expect(next.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      await device.close();
    },
  );
});

test("recording asks for the microphone only when audio is true", async () => {
  const doc = new FakeDocument();
  const videoTrack = new FakeTrack("video", { width: 640, height: 480 });
  const videoStream = new FakeStream([videoTrack]);
  const audioTrack = new FakeTrack("audio");
  const audioStream = new FakeStream([audioTrack]);
  const media = fakeMediaDevices({
    getUserMedia: async (constraints) => {
      if (constraints.audio === true) return audioStream;
      return videoStream;
    },
  });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const silent = await device.startRecording();
      expect(media.calls.length).toBe(1);
      expect(recorder.instances[0].stream.tracks).toEqual([videoTrack]);
      await silent.stop();

      const session = await device.startRecording({ audio: true });
      expect(media.calls[1]).toEqual({ audio: true });
      expect(recorder.instances[1].stream.tracks).toEqual([videoTrack, audioTrack]);
      await session.stop();
      expect(audioTrack.stops).toBe(1);
      expect(videoStream.tracks).toEqual([videoTrack]);
      expect(videoTrack.stops).toBe(0);
      await device.close();
    },
  );
});

test("recording maps microphone refusal and missing audio tracks", async () => {
  const doc = new FakeDocument();
  const videoTrack = new FakeTrack("video", { width: 640, height: 480 });
  const videoStream = new FakeStream([videoTrack]);
  const recorder = recorderFactory();
  const media = fakeMediaDevices({
    getUserMedia: async (constraints) => {
      if (constraints.audio === true) throw namedError("NotAllowedError");
      return videoStream;
    },
  });
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      await expect(device.startRecording({ audio: true })).rejects.toMatchObject({
        code: "ERR_CAMERA_MIC_PERMISSION_DENIED",
      });
      expect(recorder.instances.length).toBe(0);
      expect(videoStream.tracks).toEqual([videoTrack]);
      const next = await device.startRecording();
      await next.cancel();
      await device.close();
    },
  );

  const emptyAudio = fakeMediaDevices({
    getUserMedia: async (constraints) => {
      if (constraints.audio === true) return new FakeStream([]);
      return videoStream;
    },
  });
  const recorder2 = recorderFactory();
  const camera2 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: emptyAudio.mediaDevices }, document: doc, MediaRecorder: recorder2.ctor },
    async () => {
      const device = await camera2.open("cam-1");
      await expect(device.startRecording({ audio: true })).rejects.toMatchObject({
        code: "ERR_CAMERA_NOT_AVAILABLE",
      });
      expect(recorder2.instances.length).toBe(0);
      await device.close();
    },
  );

  const noRecorder = new Camera({ backend: backend() });
  const counted = fakeMediaDevices({
    getUserMedia: async (constraints) => {
      if (constraints.audio === true) return new FakeStream([new FakeTrack("audio")]);
      return videoStream;
    },
  });
  await withGlobals(
    { navigator: { mediaDevices: counted.mediaDevices }, document: doc, MediaRecorder: undefined },
    async () => {
      const device = await noRecorder.open("cam-1");
      await expect(device.startRecording({ audio: true })).rejects.toMatchObject({
        code: "ERR_CAMERA_NOT_AVAILABLE",
      });
      expect(counted.calls.length).toBe(1);
      await device.close();
    },
  );
});

test("recording stops audio on cancel and on an audio track interruption", async () => {
  const doc = new FakeDocument();
  const videoTrack = new FakeTrack("video", { width: 640, height: 480 });
  const videoStream = new FakeStream([videoTrack]);
  const audioTrack = new FakeTrack("audio");
  const audioStream = new FakeStream([audioTrack]);
  const media = fakeMediaDevices({
    getUserMedia: async (constraints) => {
      if (constraints.audio === true) return audioStream;
      return videoStream;
    },
  });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const cancelled = await device.startRecording({ audio: true });
      await cancelled.cancel();
      expect(audioTrack.stops).toBe(1);
      expect(recorder.instances[0].stopCalls).toBe(1);
      expect(recorder.instances[0].state).toBe("inactive");
      expect(videoStream.tracks).toEqual([videoTrack]);
      await expect(cancelled.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });

      const audioStream2 = new FakeStream([audioTrack]);
      audioTrack.stops = 0;
      audioTrack.readyState = "live";
      media.mediaDevices.getUserMedia = async (constraints: Record<string, unknown>) => {
        if (constraints.audio === true) return audioStream2;
        return videoStream;
      };
      const interrupted = await device.startRecording({ audio: true });
      audioTrack.emit("ended");
      await expect(interrupted.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
      await expect(interrupted.cancel()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      expect(audioTrack.stops).toBe(1);
      await device.close();
    },
  );
});

test("recording orientation follows the screen and locks where supported", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const recorder = recorderFactory();
  const locked: string[] = [];
  let unlocks = 0;
  const orientation: { type: string; lock: (value: string) => Promise<void>; unlock: () => void } = {
    type: "landscape-primary",
    lock: async (value: string) => {
      locked.push(value);
      orientation.type = value;
    },
    unlock: () => {
      unlocks += 1;
    },
  };
  const screen = { orientation };
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    {
      navigator: { mediaDevices: media.mediaDevices },
      document: doc,
      MediaRecorder: recorder.ctor,
      screen,
    },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording({ orientation: "landscape-left" });
      expect(locked).toEqual(["landscape-primary"]);
      expect(session.orientation()).toBe("landscape-left");
      orientation.type = "portrait-secondary";
      expect(session.orientation()).toBe("portrait-down");
      await session.stop();
      expect(unlocks).toBe(1);
      await device.close();
    },
  );

  const refusing = {
    orientation: {
      type: "portrait-primary",
      lock: async () => {
        throw namedError("NotSupportedError");
      },
    },
  };
  const recorder2 = recorderFactory();
  const camera2 = new Camera({ backend: backend() });
  await withGlobals(
    {
      navigator: { mediaDevices: media.mediaDevices },
      document: doc,
      MediaRecorder: recorder2.ctor,
      screen: refusing,
    },
    async () => {
      const device = await camera2.open("cam-1");
      await expect(device.startRecording({ orientation: "portrait-up" })).rejects.toMatchObject({
        code: "ERR_CAMERA_ORIENTATION_UNSUPPORTED",
      });
      expect(recorder2.instances.length).toBe(0);
      const session = await device.startRecording();
      expect(session.orientation()).toBe("portrait-up");
      await session.cancel();
      await device.close();
    },
  );

  const withoutLock = { orientation: { type: "landscape-secondary" } };
  const camera3 = new Camera({ backend: backend() });
  await withGlobals(
    {
      navigator: { mediaDevices: media.mediaDevices },
      document: doc,
      MediaRecorder: recorder2.ctor,
      screen: withoutLock,
    },
    async () => {
      const device = await camera3.open("cam-1");
      await expect(device.startRecording({ orientation: "landscape-right" })).rejects.toMatchObject({
        code: "ERR_CAMERA_ORIENTATION_UNSUPPORTED",
      });
      const session = await device.startRecording();
      expect(session.orientation()).toBe("landscape-right");
      await session.cancel();
      await device.close();
    },
  );

  const camera4 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder2.ctor, screen: undefined },
    async () => {
      const device = await camera4.open("cam-1");
      await expect(device.startRecording({ orientation: "portrait-down" })).rejects.toMatchObject({
        code: "ERR_CAMERA_ORIENTATION_UNSUPPORTED",
      });
      const session = await device.startRecording();
      expect(session.orientation()).toBe("portrait-up");
      await session.cancel();
      await device.close();
    },
  );
});

test("recording releases a successful orientation lock when a later start step fails", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const videoStream = new FakeStream([track]);
  let unlocks = 0;
  const screen = {
    orientation: {
      type: "portrait-primary",
      lock: async () => {},
      unlock: () => {
        unlocks += 1;
      },
    },
  };
  const media = fakeMediaDevices({
    getUserMedia: async (constraints) => {
      if (constraints.audio === true) throw namedError("NotAllowedError");
      return videoStream;
    },
  });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    {
      navigator: { mediaDevices: media.mediaDevices },
      document: doc,
      MediaRecorder: recorder.ctor,
      screen,
    },
    async () => {
      const device = await camera.open("cam-1");
      await expect(device.startRecording({ orientation: "portrait-up", audio: true })).rejects.toMatchObject({
        code: "ERR_CAMERA_MIC_PERMISSION_DENIED",
      });
      expect(unlocks).toBe(1);
      await device.close();
    },
  );
});

test("recording maps track interruptions to interrupted and resolved sessions", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording();
      track.emit("ended");
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
      await expect(session.cancel()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
      await device.close();
    },
  );

  const doc2 = new FakeDocument();
  const track2 = new FakeTrack("video", { width: 640, height: 480 });
  const media2 = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track2]) });
  const recorder2 = recorderFactory();
  const camera2 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media2.mediaDevices }, document: doc2, MediaRecorder: recorder2.ctor },
    async () => {
      const device = await camera2.open("cam-1");
      const session = await device.startRecording();
      track2.emit("mute");
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
      await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
      track2.emit("unmute");
      await device.close();
    },
  );
});

test("recording maps recorder errors, start failures and channel failures", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const silent = recorderFactory({ stopSilent: true });
  const camera = new Camera({ backend: backend({ stop: 15 }) });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: silent.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording();
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
      await device.close();
    },
  );

  const errorEvent = recorderFactory({ stopErrorEvent: true });
  const camera2 = new Camera({ backend: backend({ stop: 15 }) });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: errorEvent.ctor },
    async () => {
      const device = await camera2.open("cam-1");
      const session = await device.startRecording();
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
      await device.close();
    },
  );

  const stopThrows = recorderFactory({ stopThrows: new Error("stop failed") });
  const camera3 = new Camera({ backend: backend({ stop: 15 }) });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: stopThrows.ctor },
    async () => {
      const device = await camera3.open("cam-1");
      const session = await device.startRecording();
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
      await device.close();
    },
  );

  const badChunk: FakeBlob = {
    type: "video/webm",
    size: 3,
    arrayBuffer: async () => {
      throw new Error("unreadable");
    },
  };
  const chunkError = recorderFactory({ chunks: [badChunk] });
  const camera4 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: chunkError.ctor },
    async () => {
      const device = await camera4.open("cam-1");
      const session = await device.startRecording();
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
      await device.close();
    },
  );

  const failingStart: RecorderConfig = { startError: new Error("cannot start") };
  const startError = recorderFactory(failingStart);
  const camera5 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: startError.ctor },
    async () => {
      const device = await camera5.open("cam-1");
      await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_BACKEND" });
      failingStart.startError = undefined;
      const next = await device.startRecording();
      await next.cancel();
      await device.close();
    },
  );

  const startUnsupported = recorderFactory({ startError: namedError("NotSupportedError") });
  const camera6 = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: startUnsupported.ctor },
    async () => {
      const device = await camera6.open("cam-1");
      await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_FORMAT_UNSUPPORTED" });
      await device.close();
    },
  );
});

test("recording rejects a photo at another resolution while running", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const session = await device.startRecording();
      const same = await device.capturePhoto({ resolution: { width: 640, height: 480 } });
      expect(same.resolution).toEqual({ width: 640, height: 480 });
      await expect(device.capturePhoto({ resolution: { width: 320, height: 240 } })).rejects.toMatchObject({
        code: "ERR_CAMERA_FORMAT_UNSUPPORTED",
      });
      await session.cancel();
      await device.close();
    },
  );
});

test("device close interrupts a running recording and releases a preview", async () => {
  const doc = new FakeDocument();
  const track = new FakeTrack("video", { width: 640, height: 480 });
  const media = fakeMediaDevices({ getUserMedia: async () => new FakeStream([track]) });
  const recorder = recorderFactory();
  const camera = new Camera({ backend: backend() });
  await withGlobals(
    { navigator: { mediaDevices: media.mediaDevices }, document: doc, MediaRecorder: recorder.ctor },
    async () => {
      const device = await camera.open("cam-1");
      const preview = await device.startPreview();
      const session = await device.startRecording();
      await device.close();
      expect(track.stops).toBe(1);
      await expect(session.stop()).rejects.toMatchObject({ code: "ERR_CAMERA_INTERRUPTED" });
      await expect(preview.nextFrame()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
      await expect(device.startRecording()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
    },
  );
});

test("webBackend reports missing browser services as not available", async () => {
  const camera = new Camera({ backend: backend() });
  await withGlobals({ navigator: {} }, async () => {
    expect(await camera.permission()).toBe("not-determined");
    await expect(camera.requestPermission()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await expect(camera.devices()).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    await expect(camera.open("cam-1")).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });
  const media = fakeMediaDevices({});
  await withGlobals({ navigator: { mediaDevices: media.mediaDevices }, document: undefined }, async () => {
    await expect(camera.open("cam-1")).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
  });
});
