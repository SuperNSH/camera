export type CameraPosition = "front" | "back" | "external";

export type PermissionState = "not-determined" | "granted" | "denied";

export type Orientation = "portrait-up" | "landscape-left" | "landscape-right" | "portrait-down";

export interface CameraInfo {
  id: string;
  name: string;
  position: CameraPosition;
}

export interface Resolution {
  width: number;
  height: number;
}

export interface PhotoOptions {
  resolution?: Resolution;
  mime?: string;
}

export interface Photo {
  data: Uint8Array;
  mime: string;
  resolution: Resolution;
  orientation: Orientation;
}

export interface RecordingOptions {
  resolution?: Resolution;
  fps?: number;
  mime?: string;
  audio?: boolean;
  orientation?: Orientation;
}

export interface Recording {
  data: Uint8Array;
  mime: string;
  resolution: Resolution;
}

export interface Frame {
  data: Uint8Array;
  resolution: Resolution;
  orientation: Orientation;
}
