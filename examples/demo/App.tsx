import { mount, signal, Text, View } from "nsh";
import { asCameraError, Camera, type CameraDevice, type RecordingSession } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";
import { rustBackend } from "nsh-camera/rust";

const simulated = memoryBackend({
  devices: [{ id: "studio", name: "Studio camera", position: "back" }],
});
const camera = new Camera({ backend: simulated });
const native = new Camera({ backend: rustBackend() });

const nativeStatus = signal("checking");
const status = signal("Ready");
const lastCapture = signal("No photo yet");
const recording = signal("Nothing recording");
let device: CameraDevice | null = null;
let session: RecordingSession | null = null;

native.permission().then(
  (state) => nativeStatus.set(`native camera: ${state}`),
  (error: unknown) => nativeStatus.set(`native camera: ${asCameraError(error).code}`),
);

async function openCamera(): Promise<CameraDevice> {
  if (device !== null) return device;
  await camera.requestPermission();
  device = await camera.open("studio");
  return device;
}

async function capture(): Promise<void> {
  status.set("Focusing");
  try {
    const opened = await openCamera();
    simulated.queuePhoto({
      data: new Uint8Array(96 * 1024),
      mime: "image/jpeg",
      resolution: { width: 1280, height: 720 },
      orientation: "portrait-up",
    });
    const photo = await opened.capturePhoto({ resolution: { width: 1280, height: 720 } });
    lastCapture.set(
      `${photo.resolution.width}×${photo.resolution.height} ${photo.mime}, ${photo.data.length} bytes`,
    );
    status.set("Photo captured");
  } catch (error: unknown) {
    status.set(asCameraError(error).code);
  }
}

async function start(): Promise<void> {
  if (session !== null) {
    status.set("Already recording");
    return;
  }
  status.set("Starting the recording");
  try {
    const opened = await openCamera();
    simulated.queueRecordingData(new Uint8Array(512 * 1024));
    session = await opened.startRecording({ resolution: { width: 1280, height: 720 }, fps: 30 });
    recording.set(`recording, ${session.orientation()}`);
    status.set("Recording");
  } catch (error: unknown) {
    session = null;
    status.set(asCameraError(error).code);
  }
}

async function stop(): Promise<void> {
  if (session === null) {
    status.set("Nothing is recording");
    return;
  }
  const running = session;
  session = null;
  try {
    const clip = await running.stop();
    recording.set(
      `${clip.resolution.width}×${clip.resolution.height} ${clip.mime}, ${clip.data.length} bytes`,
    );
    status.set("Recording finished");
  } catch (error: unknown) {
    status.set(asCameraError(error).code);
  }
}

function App() {
  return (
    <View class="flex-1 gap-4 p-6 bg-background">
      <View class="gap-1">
        <Text testID="title" class="text-2xl font-semibold text-foreground">nsh-camera</Text>
        <Text testID="native" class="text-sm text-muted-foreground">{nativeStatus()}</Text>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border p-4">
        <Text class="text-sm font-medium text-foreground">Simulated camera</Text>
        <Text testID="status" class="text-sm text-muted-foreground">{status()}</Text>
        <Text testID="capture" class="text-sm text-foreground">Last photo: {lastCapture()}</Text>
        <Text testID="recording" class="text-sm text-foreground">Recording: {recording()}</Text>
      </View>

      <View class="flex-row gap-3">
        <Text testID="take" role="button" onPress={capture} class="rounded-(--radius) bg-muted px-3 py-2">
          Capture photo
        </Text>
        <Text testID="start" role="button" onPress={start} class="rounded-(--radius) bg-muted px-3 py-2">
          Start recording
        </Text>
        <Text testID="stop" role="button" onPress={stop} class="rounded-(--radius) bg-muted px-3 py-2">
          Stop
        </Text>
      </View>

      <Text class="text-xs text-muted-foreground">
        The camera API is wired through the memory backend here. No native capture backend ships yet, so a real
        camera answers ERR_CAMERA_NOT_AVAILABLE.
      </Text>
    </View>
  );
}

mount(App);
