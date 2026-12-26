/*
** wgpu_framebuffer.h
**
** Backend de renderização wgpu (Rust) para a UZDoom. Fase 2D: buffers,
** texturas, estado de render e Draw2D genérico da UZDoom.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#pragma once

#include "common/platform/win32/base_sysfb.h"
#include "wgpu_renderstate.h"

struct WgpuFfiContext;

// Herda de SystemBaseFrameBuffer (como os backends GL e Vulkan) para que a
// janela principal seja exibida e posicionada pelo código comum.
class WgpuRenderDevice : public SystemBaseFrameBuffer
{
	typedef SystemBaseFrameBuffer Super;

public:
	// O contexto é de propriedade de Win32WgpuVideo, que o destrói em Shutdown().
	WgpuRenderDevice(WgpuFfiContext* context, void* hMonitor, bool fullscreen);
	~WgpuRenderDevice();

	void InitializeState() override;
	void Update() override;
	void BeginFrame() override;
	void Draw2D() override;
	FRenderState* RenderState() override;

	IVertexBuffer* CreateVertexBuffer() override;
	IIndexBuffer* CreateIndexBuffer() override;
	IDataBuffer* CreateDataBuffer(int bindingpoint, bool ssbo, bool needsresize) override;
	IHardwareTexture* CreateHardwareTexture(int numchannels) override;

	const char* DeviceName() const override { return "wgpu"; }

private:
	WgpuFfiContext* mContext = nullptr;
	WgpuRenderState mRenderState;
	int mLastWidth = 0;
	int mLastHeight = 0;
};
