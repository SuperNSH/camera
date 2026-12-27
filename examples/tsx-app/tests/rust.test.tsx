import { expect, test } from "nsh/test";
import { Camera } from "nsh-camera";
import { rustBackend } from "nsh-camera/rust";

test("an id no device has is not available through the native bridge", async () => {
  const camera = new Camera({ backend: rustBackend() });
  await expect(camera.open("no-such-camera")).rejects.toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
});

test("an empty id never reaches the crate", async () => {
  const camera = new Camera({ backend: rustBackend() });
  await expect(camera.open("")).rejects.toMatchObject({ code: "ERR_CAMERA_INVALID_ARGUMENT" });
});

test("the device list and permission answer or fail with a camera code", async () => {
  const camera = new Camera({ backend: rustBackend() });
  const answers = await Promise.allSettled([camera.permission(), camera.devices()]);
  for (const answer of answers) {
    if (answer.status === "rejected") {
      expect(answer.reason).toMatchObject({ code: "ERR_CAMERA_NOT_AVAILABLE" });
    } else {
      expect(answer.value).toBeDefined();
    }
  }
});
