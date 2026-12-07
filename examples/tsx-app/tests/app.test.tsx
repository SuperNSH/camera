import { open, test } from "nsh/test";

test("the example wires the package and captures a photo", async () => {
  const app = await open("../App.tsx", { clock: {} });
  await app.waitFor("text:unwired default: ERR_CAMERA_NOT_AVAILABLE");
  await app.press("id:run");
  await app.waitFor("text:granted; 1 device; photo 1920x1080 image/jpeg");
});
