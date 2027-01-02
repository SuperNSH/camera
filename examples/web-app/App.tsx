import { mount, platform, signal, Text, View } from "nsh";
import { Camera, type CameraDevice } from "nsh-camera";
import { webBackend } from "nsh-camera/web";

const camera = new Camera({ backend: webBackend() });
const lines = signal<string[]>([]);
const finished = signal(false);
let device: CameraDevice | null = null;
let started = false;

function note(line: string): void {
  lines.set([...lines(), line]);
  console.log(line);
}

function expect(condition: boolean, detail: string): void {
  if (!condition) throw new Error(detail);
}

function codeOf(error: unknown): string {
  const code = (error as { code?: unknown } | null)?.code;
  return typeof code === "string" ? code : "none";
}

function opened(): CameraDevice {
  if (device === null) throw new Error("no open device");
  return device;
}

async function refusal(work: Promise<unknown>): Promise<string> {
  try {
    await work;
    return "ok";
  } catch (error) {
    return codeOf(error);
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise<void>((resolve) => {
    setTimeout(resolve, ms);
  });
}

function ascii(data: Uint8Array, from: number, to: number): string {
  return String.fromCharCode(...data.slice(from, to));
}

function validOrientation(value: string): boolean {
  return ["portrait-up", "landscape-left", "landscape-right", "portrait-down"].includes(value);
}

function checkContainer(data: Uint8Array, mime: string): void {
  const lower = mime.toLowerCase();
  if (lower.startsWith("video/mp4")) {
    expect(ascii(data, 4, 8) === "ftyp", `not MP4: ${mime}`);
    return;
  }
  if (lower.startsWith("video/webm")) {
    expect(data[0] === 0x1a && data[1] === 0x45 && data[2] === 0xdf && data[3] === 0xa3, `not WebM: ${mime}`);
    return;
  }
  throw new Error(`unexpected container ${mime}`);
}

async function check(name: string, body: () => Promise<string | void>): Promise<void> {
  try {
    const detail = await body();
    note(`ok ${name}${detail ? ` ${detail}` : ""}`);
  } catch (error) {
    const code = codeOf(error);
    const message = error instanceof Error ? error.message : String(error);
    note(`FAIL ${name}: ${code !== "none" ? `${code} ` : ""}${message}`);
  }
}

async function runChecks(): Promise<void> {
  await check("platform is web", async () => {
    expect(platform.os === "web", `platform ${platform.os}`);
    return platform.os;
  });

  await check("requestPermission grants", async () => {
    const state = await camera.requestPermission();
    expect(state === "granted", state);
    return state;
  });

  await check("permission reports a known state", async () => {
    const state = await camera.permission();
    expect(state === "granted" || state === "not-determined", state);
    return state;
  });

  await check("empty and unknown ids refuse", async () => {
    const empty = await refusal(camera.open(""));
    expect(empty === "ERR_CAMERA_INVALID_ARGUMENT", empty);
    const unknown = await refusal(camera.open("no-such-camera"));
    expect(unknown === "ERR_CAMERA_NOT_AVAILABLE", unknown);
    return `${empty}, ${unknown}`;
  });

  let firstId = "";
  await check("devices lists the fake camera", async () => {
    const devices = await camera.devices();
    expect(devices.length > 0, "no devices");
    firstId = devices[0].id;
    for (const info of devices) {
      expect(info.id.length > 0, "empty id");
      expect(info.name.length > 0, "empty name");
      expect(["front", "back", "external"].includes(info.position), info.position);
    }
    return `${devices.length} ${devices[0].name}`;
  });

  await check("open creates a device", async () => {
    expect(firstId.length > 0, "no device id");
    device = await camera.open(firstId);
    return firstId;
  });

  await check("capturePhoto gives a JPEG", async () => {
    const photo = await opened().capturePhoto();
    expect(photo.mime === "image/jpeg", photo.mime);
    expect(photo.data.length > 16, `bytes ${photo.data.length}`);
    expect(photo.data[0] === 0xff && photo.data[1] === 0xd8, "not a JPEG");
    expect(photo.resolution.width > 0 && photo.resolution.height > 0, "empty resolution");
    expect(validOrientation(photo.orientation), photo.orientation);
    return `${photo.resolution.width}x${photo.resolution.height} ${photo.data.length}`;
  });

  await check("capturePhoto gives a PNG", async () => {
    const photo = await opened().capturePhoto({ mime: "image/png" });
    expect(photo.mime === "image/png", photo.mime);
    expect(photo.data.length > 16, `bytes ${photo.data.length}`);
    expect(photo.data[0] === 0x89 && photo.data[1] === 0x50 && photo.data[2] === 0x4e && photo.data[3] === 0x47, "not a PNG");
    return `${photo.data.length}`;
  });

  await check("capturePhoto gives a WebP", async () => {
    const photo = await opened().capturePhoto({ mime: "image/webp" });
    expect(photo.mime === "image/webp", photo.mime);
    expect(photo.data.length > 16, `bytes ${photo.data.length}`);
    expect(ascii(photo.data, 0, 4) === "RIFF" && ascii(photo.data, 8, 12) === "WEBP", "not a WebP");
    return `${photo.data.length}`;
  });

  await check("unsupported photo formats refuse", async () => {
    const heic = await refusal(opened().capturePhoto({ mime: "image/heic" }));
    expect(heic === "ERR_CAMERA_FORMAT_UNSUPPORTED", heic);
    return heic;
  });

  await check("preview gives one RGBA frame", async () => {
    const preview = await opened().startPreview();
    try {
      const frame = await preview.nextFrame();
      expect(frame.data.length === frame.resolution.width * frame.resolution.height * 4, `bytes ${frame.data.length} for ${frame.resolution.width}x${frame.resolution.height}`);
      expect(frame.data.length > 0, "no bytes");
      expect(validOrientation(frame.orientation), frame.orientation);
      return `${frame.resolution.width}x${frame.resolution.height} ${frame.data.length}`;
    } finally {
      await preview.close();
    }
  });

  await check("recording gives a container", async () => {
    const session = await opened().startRecording();
    try {
      const orientation = session.orientation();
      expect(validOrientation(orientation), orientation);
      const busy = await refusal(opened().startRecording());
      expect(busy === "ERR_CAMERA_IN_PROGRESS", busy);
      await sleep(600);
      const clip = await session.stop();
      expect(clip.mime.startsWith("video/"), clip.mime);
      expect(clip.data.length > 200, `bytes ${clip.data.length}`);
      expect(clip.resolution.width > 0 && clip.resolution.height > 0, "empty resolution");
      checkContainer(clip.data, clip.mime);
      return `${clip.mime} ${clip.resolution.width}x${clip.resolution.height} ${clip.data.length} bytes ${orientation}`;
    } catch (error) {
      await session.cancel().catch(() => {});
      throw error;
    }
  });

  await check("recording with audio gives a container", async () => {
    const session = await opened().startRecording({ audio: true });
    try {
      await sleep(600);
      const clip = await session.stop();
      expect(clip.mime.startsWith("video/"), clip.mime);
      expect(clip.data.length > 200, `bytes ${clip.data.length}`);
      checkContainer(clip.data, clip.mime);
      return `${clip.mime} ${clip.data.length}`;
    } catch (error) {
      await session.cancel().catch(() => {});
      throw error;
    }
  });

  await check("cancel resolves the session once", async () => {
    const session = await opened().startRecording();
    await sleep(100);
    await session.cancel();
    const again = await refusal(session.stop());
    expect(again === "ERR_CAMERA_ALREADY_RESOLVED", again);
    return again;
  });

  await check("close releases the device", async () => {
    await opened().close();
    const after = await refusal(opened().capturePhoto());
    expect(after === "ERR_CAMERA_ALREADY_RESOLVED", after);
    return after;
  });
}

async function main(): Promise<void> {
  try {
    await runChecks();
  } catch (error) {
    note(`FAIL harness: ${error instanceof Error ? error.message : String(error)}`);
  } finally {
    finished.set(true);
  }
}

const failures = () => lines().filter((line) => line.startsWith("FAIL "));
const passes = () => lines().filter((line) => !line.startsWith("FAIL "));

function App() {
  if (!started) {
    started = true;
    void main();
  }
  return (
    <View class="flex-1 gap-1 p-4">
      {finished() ? (
        <Text testID="finished" class="text-foreground">
          {`finished, ${failures().length} failed`}
        </Text>
      ) : null}
      {failures().map((line) => (
        <Text class="text-foreground">{line}</Text>
      ))}
      {passes().map((line) => (
        <Text class="text-foreground">{line}</Text>
      ))}
    </View>
  );
}

mount(App);
