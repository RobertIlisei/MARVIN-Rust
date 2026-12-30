# ADR-0019 — The brain is drawn on the graphics processor

**Status:** Accepted · **Date:** 2026-05-17

## Context

The brain shows what MARVIN is doing. It is thousands of moving particles that must not take time from the chat beside them, and it runs all day.

## Decision

1. **MetalKit draws it.** One `MTKView`, with the particle physics in a compute kernel.
2. **The small serial work stays on the main actor:** time, rotation and the attractors. The kernel receives them each frame as a fixed set of values and handles one particle at a time.
3. **One accumulation texture.** Each frame fades it a little and draws the particles over it; the result is then drawn to the screen. There is no second texture to swap with.
4. **The shaders are compiled from a string when the view is made,** so that Xcode and the Swift package build the same way and nothing has to be found in a bundle.
5. **It costs less when nobody needs it.** 60 frames a second at work, 30 when idle, 10 with reduced motion and while the window is being resized. It stops while the window is hidden, and with reduced motion once it has settled.

## Consequences

- The Swift and shader copies of each structure must have the same fields in the same order. A mistake shows at once as a broken picture.

## Where it is enforced

- `macos/MARVIN/BrainMetalView.swift`, `macos/MARVIN/BrainGPUSimulation.swift`, `macos/MARVIN/BrainShaders.swift`.
