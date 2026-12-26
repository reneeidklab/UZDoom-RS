/*
** wgpu_buffers.cpp
**
** Buffers do backend wgpu. Ver wgpu_buffers.h.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#include "wgpu_buffers.h"
#include "wgpu_renderstate.h"

void WgpuDataBuffer::BindRange(FRenderState* state, size_t start, size_t length)
{
	WgpuRenderState* renderState = dynamic_cast<WgpuRenderState*>(state);
	if (!renderState || !Memory() || length < 64 || start + 64 > Size())
		return;

	const uint8_t* block = static_cast<const uint8_t*>(Memory()) + start;
	renderState->SetProjection(block);
	// O mesmo bloco traz uGlobVis e uPalLightLevels (usados pela luz de setor).
	renderState->SetViewpointLighting(block, length);
}
