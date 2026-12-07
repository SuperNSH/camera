import type {
  CameraInfo,
  Frame,
  Orientation,
  PermissionState,
  Photo,
  PhotoOptions,
  Recording,
  RecordingOptions,
} from "./options";

export interface CameraBackend {
  permission(): Promise<PermissionState>;
  requestPermission(): Promise<PermissionState>;
  devices(): Promise<CameraInfo[]>;
  openDevice(id: string): Promise<CameraDeviceBackend>;
}

export interface CameraDeviceBackend {
  capturePhoto(options?: PhotoOptions): Promise<Photo>;
  startPreview(): Promise<PreviewBackend>;
  startRecording(options?: RecordingOptions): Promise<RecordingSessionBackend>;
  close(): Promise<void>;
}

export interface PreviewBackend {
  nextFrame(): Promise<Frame>;
  close(): Promise<void>;
}

export interface RecordingSessionBackend {
  orientation(): Orientation;
  stop(): Promise<Recording>;
  cancel(): Promise<void>;
}
