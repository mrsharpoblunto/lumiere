import type { IAudioPlayer } from "../audio-player-type.ts";
import type { ILocationService } from "../location-service-type.ts";

export type DebugParamTime = { value: number; type: "time" };
export type DebugParamNumber = {
  value: number;
  type: "number";
  min: number;
  max: number;
  increment: number;
};
export type DebugParam = DebugParamTime | DebugParamNumber;

export interface IVisualization {
  name: string;
  audio?: string;
  volume: number;
  debugParams?: Record<string, DebugParam>;
  render: (
    rgbaOut: Uint8Array,
    audio: IAudioPlayer,
    location: ILocationService,
    dt: number,
    t: number
  ) => void;
  free?: () => void;
}
