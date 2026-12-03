"""Display: will convert core framebuffers for SDL2 streaming textures.

Planned: the core emits 15-bit colour words, NumPy expands them to RGBA in one
vectorized step, and the frontend uploads the result to a streaming texture.
Not implemented yet (the PPU arrives in a later milestone).
"""