"""Pure NumPy conversions for the desktop frontend.


No SDL and no emulator state here. These functions take the bytes the core
returns and produce the layouts SDL consumes.
"""
import numpy as np


FB_WIDTH = 512  # output columns; the core doubles every column of a 256-wide line
FB_HEIGHT = 224
FB_BYTES = FB_WIDTH * FB_HEIGHT * 2



def expand_bgr555(framebuffer):
    """Expands the core framebuffer to RGBA8888, shape (224, 512, 4), uint8.

    The input is 512 x 224 little-endian BGR555 words (bit 15 unused). Alpha is
    always 255. A 5-bit level v becomes (v << 3) | (v >> 2): 0 maps to 0 and 31
    maps to 255.
    """
    if len(framebuffer) != FB_BYTES:
        raise ValueError(f"framebuffer must be {FB_BYTES} bytes, got {len(framebuffer)}")
    words = np.frombuffer(framebuffer, dtype="<u2").reshape(FB_HEIGHT, FB_WIDTH)
    out = np.empty((FB_HEIGHT, FB_WIDTH, 4), dtype=np.uint8)
    for channel, shift in ((0, 0), (1, 5), (2, 10)):
        level = (words >> shift) & 0x1F
        out[:, :, channel] = ((level << 3) | (level >> 2)).astype(np.uint8)
    out[:, :, 3] = 255
    return out



def planar_to_interleaved(audio):
    """Turns get_audio() output into interleaved L, R int16 bytes.

    The input is every left sample, then every right sample. The output is the
    L, R, L, R order that SDL's audio queue takes.
    """
    if not audio:
        return b""
    if len(audio) % 4:
        raise ValueError("audio must hold whole stereo frames (4 bytes each)")
    samples = np.frombuffer(audio, dtype="<i2")
    left, right = samples.reshape(2, -1)
    return np.column_stack((left, right)).astype("<i2").tobytes()
