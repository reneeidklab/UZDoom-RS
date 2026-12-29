/*
** hw_fsr.h
**
** Renderer-agnostic state for AMD FSR 3 upscaling: jitter, render size and camera matrices.
** Only the Vulkan renderer sets `active`; every other backend leaves it false,
** so everything here is a no-op there.
**
**---------------------------------------------------------------------------
**
** Copyright 2017-2025 GZDoom Maintainers and Contributors
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
**
*/

#pragma once

#include <cmath>
#include <cstring>
#include "matrix.h"

struct HWFSRState
{
	bool active = false;      // FSR upscaling runs this frame (Vulkan only)
	float scale = 1.f;        // per-dimension upscale ratio of the preset (1.0 = native)
	float jitterX = 0.f;      // subpixel jitter in render-resolution pixels (from ffxQuery)
	float jitterY = 0.f;
	int renderWidth = 0;      // internal (render) resolution of the scene; 0 = FSR skipped this frame
	int renderHeight = 0;
	int outputLeft = 0;       // display-resolution scene rectangle before internal scaling
	int outputTop = 0;
	int outputWidth = 0;
	int outputHeight = 0;

	// Main view camera for this frame, column-major, jittered projection included.
	float viewProj[16] = {};
	float invViewProj[16] = {};
	float fovY = 1.f;         // vertical field of view in radians
	bool matricesValid = false;
};

inline HWFSRState hw_fsr;

// Preset index -> per-dimension scale. Same table as rust/uzdoom-renderer-wgpu/src/upscale.rs.
inline float hw_FSRPresetScale(int preset)
{
	switch (preset)
	{
	case 1: return 1.3f;   // Ultra Quality
	case 2: return 1.5f;   // Quality
	case 3: return 1.7f;   // Balanced
	case 4: return 2.0f;   // Performance
	default: return 1.0f;  // Native
	}
}

// Adds the FSR jitter to a projection matrix, following the AMD FSR 3 integration guide:
// jitteredProjection = translate(2*jx/renderW, -2*jy/renderH) * projection.
inline void hw_FSRApplyJitter(VSMatrix &projection)
{
	if (!hw_fsr.active || hw_fsr.renderWidth <= 0 || hw_fsr.renderHeight <= 0)
		return;

	VSMatrix jitter;
	jitter.loadIdentity();
	jitter.translate(2.0f * hw_fsr.jitterX / hw_fsr.renderWidth, -2.0f * hw_fsr.jitterY / hw_fsr.renderHeight, 0.0f);
	jitter.multMatrix(projection);
	projection = jitter;
}

// Stores the main view's view-projection and its inverse. Call after the view matrix is set up.
inline void hw_FSRCaptureMatrices(const VSMatrix &projection, const VSMatrix &view)
{
	if (!hw_fsr.active)
		return;

	VSMatrix vp = projection;
	vp.multMatrix(view);
	memcpy(hw_fsr.viewProj, vp.get(), sizeof(hw_fsr.viewProj));

	VSMatrix inv;
	hw_fsr.matricesValid = vp.inverseMatrix(inv);
	if (hw_fsr.matricesValid)
		memcpy(hw_fsr.invViewProj, inv.get(), sizeof(hw_fsr.invViewProj));

	// P[5] = 1 / tan(fovY / 2) for a perspective projection; unaffected by the jitter translation.
	const float p5 = projection.get()[5];
	hw_fsr.fovY = p5 != 0.f ? 2.0f * atanf(1.0f / fabsf(p5)) : 1.0f;
}
