import { signal, Text, View } from "nsh";
import { asCameraError, Camera } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";

const camera = new Camera({
  backend: memoryBackend({ devices: [{ id: "studio", name: "Studio camera", position: "back" }] }),
});

export function CameraScreen() {
  const status = signal("Ready");

  async function capture() {
    try {
      const device = await camera.open("studio");
      const photo = await device.capturePhoto({ resolution: { width: 1280, height: 720 } });
      await device.close();
      status.set(`${photo.resolution.width}x${photo.resolution.height} ${photo.mime}`);
    } catch (error: unknown) {
      status.set(asCameraError(error).code);
    }
  }

  return (
    <View class="gap-3 p-4">
      <Text class="text-foreground">{status()}</Text>
      <Text role="button" onPress={capture} class="rounded-(--radius) bg-muted px-3 py-2">
        Capture photo
      </Text>
    </View>
  );
}
