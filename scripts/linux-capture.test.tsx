import { expect, test } from "nsh/test";
import { Camera } from "nsh-camera";
import { rustBackend } from "nsh-camera/rust";

test("a real Linux camera answers through the native bridge", async () => {
  const camera = new Camera({ backend: rustBackend() });
  expect(await camera.requestPermission()).toBe("granted");
  const found = (await camera.devices()).find((info) => info.name.includes("raw"));
  expect(found).toBeDefined();

  const device = await camera.open(found!.id);
  const photo = await device.capturePhoto();
  expect(photo.mime).toBe("image/jpeg");
  expect([photo.data[0], photo.data[1]]).toEqual([0xff, 0xd8]);
  expect(photo.resolution).toEqual({ width: 640, height: 480 });

  const preview = await device.startPreview();
  const frame = await preview.nextFrame();
  expect(frame.data.length).toBe(640 * 480 * 4);
  await preview.close();

  const session = await device.startRecording({ audio: true });
  await new Promise((resolve) => setTimeout(resolve, 2000));
  const recording = await session.stop();
  expect(recording.mime).toBe("video/mp4");
  expect(recording.data.length).toBeGreaterThan(1000);

  await device.close();
  await expect(device.capturePhoto()).rejects.toMatchObject({ code: "ERR_CAMERA_ALREADY_RESOLVED" });
});
