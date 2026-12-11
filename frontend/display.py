"""Display: one SDL2 window with one streaming RGBA texture.


The framebuffer from the core goes through frontend.convert.expand_bgr555 and
then into the texture. The texture is FB_WIDTH (512) columns wide. The window
is DISPLAY_COLUMNS (256) columns wide, so SDL halves the texture horizontally.
The core doubles every column of a 256-wide picture, so for those pictures the
halving is exact. Hi-res pictures will need a different rule.
SDL does the scaling with nearest-neighbour filtering. The renderer does not
sync to vsync, because the frontend paces the emulator.
"""


from __future__ import annotations


import ctypes


import sdl2


from frontend.convert import FB_HEIGHT, FB_WIDTH, expand_bgr555


DEFAULT_SCALE = 3
TEXTURE_PITCH = FB_WIDTH * 4
# Window width in logical columns: half the texture. See the module docstring.
DISPLAY_COLUMNS = FB_WIDTH // 2



def _sdl_error() -> str:
    return sdl2.SDL_GetError().decode("utf-8", "replace")



class Display:
    def __init__(self, title: str = "SuperDuperNES", scale: int = DEFAULT_SCALE) -> None:
        if scale < 1:
            raise ValueError(f"scale must be at least 1, got {scale}")
        self.window = None
        self.renderer = None
        self.texture = None
        self._video_started = False
        if sdl2.SDL_InitSubSystem(sdl2.SDL_INIT_VIDEO) != 0:
            raise RuntimeError(f"SDL video init failed: {_sdl_error()}")
        self._video_started = True
        try:
            self._create(title, scale)
        except Exception:
            self.close()
            raise

    def _create(self, title: str, scale: int) -> None:
        sdl2.SDL_SetHint(sdl2.SDL_HINT_RENDER_SCALE_QUALITY, b"nearest")
        self.window = sdl2.SDL_CreateWindow(
            title.encode("utf-8"),
            sdl2.SDL_WINDOWPOS_CENTERED,
            sdl2.SDL_WINDOWPOS_CENTERED,
            DISPLAY_COLUMNS * scale,
            FB_HEIGHT * scale,
            sdl2.SDL_WINDOW_SHOWN,
        )
        if not self.window:
            raise RuntimeError(f"SDL window failed: {_sdl_error()}")
        self.renderer = sdl2.SDL_CreateRenderer(self.window, -1, 0)
        if not self.renderer:
            raise RuntimeError(f"SDL renderer failed: {_sdl_error()}")
        self.texture = sdl2.SDL_CreateTexture(
            self.renderer,
            sdl2.SDL_PIXELFORMAT_ABGR8888,
            sdl2.SDL_TEXTUREACCESS_STREAMING,
            FB_WIDTH,
            FB_HEIGHT,
        )
        if not self.texture:
            raise RuntimeError(f"SDL texture failed: {_sdl_error()}")

    def present(self, framebuffer: bytes) -> None:
        rgba = expand_bgr555(framebuffer)
        pixels = rgba.ctypes.data_as(ctypes.c_void_p)
        if sdl2.SDL_UpdateTexture(self.texture, None, pixels, TEXTURE_PITCH) != 0:
            raise RuntimeError(f"SDL texture update failed: {_sdl_error()}")
        sdl2.SDL_RenderClear(self.renderer)
        sdl2.SDL_RenderCopy(self.renderer, self.texture, None, None)
        sdl2.SDL_RenderPresent(self.renderer)

    def close(self) -> None:
        if self.texture:
            sdl2.SDL_DestroyTexture(self.texture)
        self.texture = None
        if self.renderer:
            sdl2.SDL_DestroyRenderer(self.renderer)
        self.renderer = None
        if self.window:
            sdl2.SDL_DestroyWindow(self.window)
        self.window = None
        if self._video_started:
            sdl2.SDL_QuitSubSystem(sdl2.SDL_INIT_VIDEO)
        self._video_started = False
