import type { CameraDeviceBackend, PreviewBackend, RecordingSessionBackend } from "./backend";
import { asCameraError, cameraError } from "./errors";
import type { Frame, Orientation, Photo, PhotoOptions, Recording, RecordingOptions } from "./options";

export async function settle<T>(operation: () => Promise<T>): Promise<T> {
  try {
    return await operation();
  } catch (error: unknown) {
    throw asCameraError(error);
  }
}

export class CameraDevice {
  private readonly backend: CameraDeviceBackend;
  private closed = false;
  private recordingBusy = false;

  constructor(backend: CameraDeviceBackend) {
    this.backend = backend;
  }

  capturePhoto(options: PhotoOptions = {}): Promise<Photo> {
    if (options.mime === "") {
      return Promise.reject(cameraError("ERR_CAMERA_INVALID_ARGUMENT"));
    }
    if (this.closed) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    return settle(() => this.backend.capturePhoto(options));
  }

  startPreview(): Promise<PreviewStream> {
    if (this.closed) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    return settle(() => this.backend.startPreview()).then((backend) => new PreviewStream(backend));
  }

  startRecording(options: RecordingOptions = {}): Promise<RecordingSession> {
    if (options.mime === "" || options.fps === 0) {
      return Promise.reject(cameraError("ERR_CAMERA_INVALID_ARGUMENT"));
    }
    if (this.closed) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    if (this.recordingBusy) return Promise.reject(cameraError("ERR_CAMERA_IN_PROGRESS"));
    this.recordingBusy = true;
    return settle(() => this.backend.startRecording(options)).then(
      (backend) => new RecordingSession(backend, () => {
        this.recordingBusy = false;
      }),
      (error: unknown) => {
        this.recordingBusy = false;
        throw error;
      },
    );
  }

  close(): Promise<void> {
    if (this.closed) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    this.closed = true;
    return settle(() => this.backend.close());
  }
}

export class PreviewStream {
  private readonly backend: PreviewBackend;
  private closed = false;

  constructor(backend: PreviewBackend) {
    this.backend = backend;
  }

  nextFrame(): Promise<Frame> {
    if (this.closed) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    return settle(() => this.backend.nextFrame());
  }

  close(): Promise<void> {
    if (this.closed) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    this.closed = true;
    return settle(() => this.backend.close());
  }
}

export class RecordingSession {
  private readonly backend: RecordingSessionBackend;
  private readonly finish: () => void;
  private resolved = false;

  constructor(backend: RecordingSessionBackend, finish: () => void) {
    this.backend = backend;
    this.finish = finish;
  }

  orientation(): Orientation {
    return this.backend.orientation();
  }

  stop(): Promise<Recording> {
    if (this.resolved) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    this.resolved = true;
    return settle(() => this.backend.stop()).then(
      (recording) => {
        this.finish();
        return recording;
      },
      (error: unknown) => {
        this.finish();
        throw error;
      },
    );
  }

  cancel(): Promise<void> {
    if (this.resolved) return Promise.reject(cameraError("ERR_CAMERA_ALREADY_RESOLVED"));
    this.resolved = true;
    return settle(() => this.backend.cancel()).then(
      () => this.finish(),
      (error: unknown) => {
        this.finish();
        throw error;
      },
    );
  }
}
