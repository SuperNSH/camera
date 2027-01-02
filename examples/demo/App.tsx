import { mount, platform, signal, Text, View } from "nsh";
import { asCameraError, Camera, type CameraDevice, type RecordingSession, webBackend } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";
import { rustBackend } from "nsh-camera/rust";

const simulated = memoryBackend({
  devices: [{ id: "studio", name: "Studio camera", position: "back" }],
});
const memory = new Camera({ backend: simulated });
const native = new Camera({ backend: platform.os === "web" ? webBackend() : rustBackend() });

const real = signal(false);
const nativeStatus = signal("checking");
const status = signal("Ready");
const lastCapture = signal("No photo yet");
const recording = signal("Nothing recording");
const preview = signal("No frame yet");
let device: CameraDevice | null = null;
let session: RecordingSession | null = null;
let busy = false;

native.permission().then(
  (state) => nativeStatus.set(`native camera: ${state}`),
  (error: unknown) => nativeStatus.set(`native camera: ${asCameraError(error).code}`),
);

async function openCamera(): Promise<CameraDevice> {
  if (device !== null) return device;
  if (!real()) {
    await memory.requestPermission();
    device = await memory.open("studio");
    return device;
  }
  await native.requestPermission();
  const [first] = await native.devices();
  device = await native.open(first?.id ?? "none");
  return device;
}

async function run(work: () => Promise<void>): Promise<void> {
  if (busy) return;
  busy = true;
  try {
    await work();
  } catch (error: unknown) {
    status.set(asCameraError(error).code);
  }
  busy = false;
}

async function switchSource(): Promise<void> {
  await session?.cancel();
  session = null;
  const opened = device;
  device = null;
  await opened?.close();
  real.set(!real());
  lastCapture.set("No photo yet");
  recording.set("Nothing recording");
  preview.set("No frame yet");
  status.set("Ready");
}

async function capture(): Promise<void> {
  status.set("Focusing");
  const opened = await openCamera();
  if (!real()) {
    simulated.queuePhoto({
      data: new Uint8Array(96 * 1024),
      mime: "image/jpeg",
      resolution: { width: 1280, height: 720 },
      orientation: "portrait-up",
    });
  }
  const photo = await opened.capturePhoto();
  lastCapture.set(
    `${photo.resolution.width}×${photo.resolution.height} ${photo.mime}, ${photo.data.length} bytes`,
  );
  status.set("Photo captured");
}

async function readFrame(): Promise<void> {
  status.set("Reading a frame");
  const opened = await openCamera();
  if (!real()) {
    simulated.queueFrames([
      { data: new Uint8Array(64 * 36 * 4), resolution: { width: 64, height: 36 }, orientation: "portrait-up" },
    ]);
  }
  const stream = await opened.startPreview();
  try {
    const frame = await stream.nextFrame();
    preview.set(`${frame.resolution.width}×${frame.resolution.height}, ${frame.data.length} bytes`);
    status.set("Frame read");
  } finally {
    await stream.close();
  }
}

async function start(): Promise<void> {
  if (session !== null) {
    status.set("Already recording");
    return;
  }
  status.set("Starting the recording");
  const opened = await openCamera();
  if (!real()) simulated.queueRecordingData(new Uint8Array(512 * 1024));
  session = await opened.startRecording({ audio: real() });
  recording.set(`recording, ${session.orientation()}`);
  status.set("Recording");
}

async function stop(): Promise<void> {
  if (session === null) {
    status.set("Nothing is recording");
    return;
  }
  const running = session;
  session = null;
  const clip = await running.stop();
  recording.set(
    `${clip.resolution.width}×${clip.resolution.height} ${clip.mime}, ${clip.data.length} bytes`,
  );
  status.set("Recording finished");
}

function Button(props: { id: string; label: string; onPress: () => Promise<void> }) {
  return (
    <Text
      testID={props.id}
      role="button"
      onPress={() => run(props.onPress)}
      class="rounded-(--radius) bg-muted px-3 py-2"
    >
      {props.label}
    </Text>
  );
}

function App() {
  return (
    <View class="flex-1 pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)] bg-background">
      <View class="flex-1 gap-4 p-6">
        <View class="gap-1">
          <Text testID="title" class="text-2xl font-semibold text-foreground">nsh-camera</Text>
          <Text testID="native" class="text-sm text-muted-foreground">{nativeStatus()}</Text>
        </View>

        <View class="gap-2 rounded-(--radius) border border-border p-4">
          <Text testID="source" class="text-sm font-medium text-foreground">
            {real() ? "Real camera" : "Simulated camera"}
          </Text>
          <Text testID="status" class="text-sm text-muted-foreground">{status()}</Text>
          <Text testID="capture" class="text-sm text-foreground">Last photo: {lastCapture()}</Text>
          <Text testID="preview" class="text-sm text-foreground">Preview frame: {preview()}</Text>
          <Text testID="recording" class="text-sm text-foreground">Recording: {recording()}</Text>
        </View>

        <View class="flex-row flex-wrap gap-3">
          <Button id="switch" label="Switch camera source" onPress={switchSource} />
          <Button id="take" label="Capture photo" onPress={capture} />
          <Button id="frame" label="Read a frame" onPress={readFrame} />
          <Button id="start" label="Start recording" onPress={start} />
          <Button id="stop" label="Stop" onPress={stop} />
        </View>

        <Text class="text-xs text-muted-foreground">
          The simulated camera uses the memory backend. The real camera uses this platform's capture service: the
          browser's camera APIs on the web, and the native crate elsewhere, answering ERR_CAMERA_NOT_AVAILABLE where
          there is none.
        </Text>
      </View>
    </View>
  );
}

mount(App);
