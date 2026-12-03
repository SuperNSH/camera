import type { CameraBackend } from "./backend";
import { CameraDevice, settle } from "./device";
import { cameraError } from "./errors";
import type { CameraInfo, PermissionState } from "./options";

export class Camera {
  private readonly backend: CameraBackend;

  constructor(options: { backend?: CameraBackend } = {}) {
    this.backend = options.backend ?? unwiredBackend();
  }

  permission(): Promise<PermissionState> {
    return settle(() => this.backend.permission());
  }

  requestPermission(): Promise<PermissionState> {
    return settle(() => this.backend.requestPermission());
  }

  devices(): Promise<CameraInfo[]> {
    return settle(() => this.backend.devices());
  }

  open(id: string): Promise<CameraDevice> {
    if (id === "") return Promise.reject(cameraError("ERR_CAMERA_INVALID_ARGUMENT"));
    return settle(() => this.backend.openDevice(id)).then((backend) => new CameraDevice(backend));
  }
}

function unwiredBackend(): CameraBackend {
  const missing = <T>(): Promise<T> => Promise.reject(cameraError("ERR_CAMERA_NOT_AVAILABLE"));
  return {
    permission: missing,
    requestPermission: missing,
    devices: missing,
    openDevice: missing,
  };
}
