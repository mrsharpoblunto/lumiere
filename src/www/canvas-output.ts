export class CanvasOutput {
  private _ctx: CanvasRenderingContext2D;
  private _width: number;
  private _height: number;
  private _image: ImageData;
  public readonly rgbaBuffer: Uint8Array;

  constructor(width: number, height: number, canvas: HTMLCanvasElement) {
    this._ctx = canvas.getContext("2d", { alpha: false })!;
    this._width = width;
    this._height = height;
    this._image = this._ctx.createImageData(width, height);
    this.rgbaBuffer = new Uint8Array(
      this._image.data.buffer,
      this._image.data.byteOffset,
      this._image.data.byteLength
    );
  }

  width(): number {
    return this._width;
  }

  height(): number {
    return this._height;
  }

  present(): void {
    this._ctx.putImageData(this._image, 0, 0);
  }
}
