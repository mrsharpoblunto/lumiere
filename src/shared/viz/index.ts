import initWasm, {
  WasmConnectVisualization,
  WasmVisualization,
  visualization_count,
} from "../wasm/pixelheart_wasm.js";
import type { IAudioPlayer } from "../audio-player-type.ts";
import type { ILocationService } from "../location-service-type.ts";
import type { DebugParam, IVisualization } from "./visualization-type.ts";

let wasmInitPromise: Promise<unknown> | null = null;

function ensureWasmReady(): Promise<unknown> {
  if (!wasmInitPromise) {
    wasmInitPromise = initWasm();
  }
  return wasmInitPromise;
}

type RawDebugParam =
  | { name: string; type: "time"; value: number }
  | {
      name: string;
      type: "number";
      value: number;
      min: number;
      max: number;
      increment: number;
    };

function buildDebugParams(
  wasmViz: WasmVisualization
): Record<string, DebugParam> | undefined {
  const raw = JSON.parse(wasmViz.debug_params_json()) as RawDebugParam[];
  if (raw.length === 0) {
    return undefined;
  }

  const params: Record<string, DebugParam> = {};
  for (const spec of raw) {
    let currentValue = spec.value;
    const paramObj: Record<string, unknown> =
      spec.type === "time"
        ? { type: "time" }
        : {
            type: "number",
            min: spec.min,
            max: spec.max,
            increment: spec.increment,
          };

    Object.defineProperty(paramObj, "value", {
      enumerable: true,
      get: () => currentValue,
      set: (v: number) => {
        currentValue = v;
        wasmViz.set_debug_param(spec.name, v);
      },
    });

    params[spec.name] = paramObj as DebugParam;
  }
  return params;
}

export async function loadVisualizations(
  width: number,
  height: number
): Promise<IVisualization[]> {
  await ensureWasmReady();

  const count = visualization_count();
  const baseSeed = (Date.now() ^ Math.floor(Math.random() * 0xffffffff)) >>> 0;
  const result: IVisualization[] = [];

  for (let i = 0; i < count; i++) {
    const wasmViz = new WasmVisualization(i, width, height, (baseSeed + i) >>> 0);
    const debugParams = buildDebugParams(wasmViz);
    const audio = wasmViz.audio();
    const viz: IVisualization = {
      name: wasmViz.name(),
      ...(audio ? { audio } : {}),
      volume: wasmViz.volume(),
      ...(debugParams ? { debugParams } : {}),
      render: (
        rgbaOut: Uint8Array,
        audioPlayer: IAudioPlayer,
        locationService: ILocationService,
        dt: number,
        t: number
      ) => {
        const loc = locationService.getLocation();
        const tzOffsetSecs = -new Date(t).getTimezoneOffset() * 60;
        const queued = wasmViz.tick(
          dt,
          t,
          tzOffsetSecs,
          loc.latitude,
          loc.longitude,
          rgbaOut
        );
        if (queued) {
          audioPlayer.queue(queued);
        }
      },
      free: () => {
        wasmViz.free();
      },
    };
    result.push(viz);
  }

  return result;
}

/**
 * Loads the "Connect" Web UI QR code visualization (non-www device builds only).
 */
export async function loadConnectVisualization(
  url: string,
  width: number,
  height: number
): Promise<IVisualization> {
  await ensureWasmReady();

  const wasmConnect = new WasmConnectVisualization(url, width, height);
  return {
    name: "Connect",
    volume: 0,
    render: (
      rgbaOut: Uint8Array,
      _audioPlayer: IAudioPlayer,
      _locationService: ILocationService,
      dt: number
    ) => {
      wasmConnect.tick(dt, rgbaOut);
    },
    free: () => {
      wasmConnect.free();
    },
  };
}
