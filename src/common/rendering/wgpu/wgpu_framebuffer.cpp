/*
** wgpu_framebuffer.cpp
**
** Backend de renderização wgpu (Rust) para a UZDoom. Fase 2D.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#include <windows.h>

#include "wgpu_framebuffer.h"
#include "wgpu_buffers.h"
#include "wgpu_texture.h"
#include "uzdoom_renderer_wgpu.h"

#include "v_video.h"
#include "v_draw.h"
#include "v_2ddrawer.h"
#include "flatvertices.h"
#include "hw_viewpointbuffer.h"
#include "printf.h"

// Diagnóstico temporário: resumo a cada N frames, visível no console (-stdout).
static int wgpuDiagFrame = 0;
static const int WGPU_DIAG_EVERY = 60;

// Mesmo desenho 2D genérico usado pelo backend GL (hw_draw2d.cpp).
void Draw2D(F2DDrawer* drawer, FRenderState& state);
extern F2DDrawer* twod;

WgpuRenderDevice::WgpuRenderDevice(WgpuFfiContext* context, void* hMonitor, bool fullscreen)
	: SystemBaseFrameBuffer(hMonitor, fullscreen), mContext(context), mRenderState(context)
{
	vendorstring = "wgpu";
	mRenderState.Reset();

	// A base já posicionou e exibiu a janela. A superfície foi configurada
	// antes, com o tamanho inicial, então ajustamos para o tamanho final.
	mLastWidth = GetClientWidth();
	mLastHeight = GetClientHeight();
	if (mContext && mLastWidth > 0 && mLastHeight > 0)
	{
		uzrs_wgpu_resize(mContext, (uint32_t)mLastWidth, (uint32_t)mLastHeight);
	}
}

WgpuRenderDevice::~WgpuRenderDevice()
{
	// Os buffers usam o contexto, que ainda existe aqui. O contexto só é
	// destruído depois, por Win32WgpuVideo::Shutdown().
	delete mViewpoints;
	mViewpoints = nullptr;
	delete mVertexData;
	mVertexData = nullptr;
	mContext = nullptr;
}

void WgpuRenderDevice::InitializeState()
{
	// Calcula mOutputLetterbox, mScreenViewport e mGameScreenWidth/Height.
	// Sem isso, ScaleCoordsFromWindow e ScreenToWindowX dividem por zero/lixo.
	SetViewportRects(nullptr);

	// Os buffers de vértice e de viewpoint são criados no backend atual.
	// Luzes, ossos e céu ficam para a etapa 3D.
	if (!mVertexData)
		mVertexData = new FFlatVertexBuffer(GetWidth(), GetHeight(), 1);
	if (!mViewpoints)
		mViewpoints = new HWViewpointBuffer(1);
}

void WgpuRenderDevice::BeginFrame()
{
	SetViewportRects(nullptr);
	if (mViewpoints)
		mViewpoints->Clear();
}

void WgpuRenderDevice::Update()
{
	if (!mContext)
		return;

	// Sempre chama o fim de frame, mesmo minimizado, para descartar os comandos.
	int w = GetClientWidth();
	int h = GetClientHeight();
	if (w > 0 && h > 0 && (w != mLastWidth || h != mLastHeight))
	{
		uzrs_wgpu_resize(mContext, (uint32_t)w, (uint32_t)h);
		mLastWidth = w;
		mLastHeight = h;
	}

	// A engine só monta a lista 2D em twod e chama Update(). Quem desenha é o
	// backend: o GL faz isso no Flush(). Então executamos o Draw2D aqui.
	Draw2D();

	auto clamp01 = [](float v) { return v < 0.f ? 0.f : (v > 1.f ? 1.f : v); };

	if (wgpuDiagFrame % WGPU_DIAG_EVERY == 0)
	{
		uint32_t stats[3] = { 0, 0, 0 };
		uzrs_wgpu_debug_stats(mContext, stats);
		Printf("wgpu diag: frame %d Update: pending=%u textures=%u buffers=%u client=%dx%d twod_cmds=%d\n",
			wgpuDiagFrame, stats[0], stats[1], stats[2], w, h, twod->DrawCount());
	}
	wgpuDiagFrame++;

	uzrs_wgpu_end_frame(mContext,
		(double)clamp01(mSceneClearColor[0]),
		(double)clamp01(mSceneClearColor[1]),
		(double)clamp01(mSceneClearColor[2]),
		(double)clamp01(mSceneClearColor[3]));

	// Os desenhos deste frame já foram enviados; sem limpar, se acumulariam.
	twod->Clear();
}

void WgpuRenderDevice::Draw2D()
{
	::Draw2D(twod, mRenderState);
}

FRenderState* WgpuRenderDevice::RenderState()
{
	return &mRenderState;
}

IVertexBuffer* WgpuRenderDevice::CreateVertexBuffer()
{
	return new WgpuVertexBuffer(mContext, WgpuBufferKind_Vertex);
}

IIndexBuffer* WgpuRenderDevice::CreateIndexBuffer()
{
	return new WgpuIndexBuffer(mContext, WgpuBufferKind_Index);
}

IDataBuffer* WgpuRenderDevice::CreateDataBuffer(int bindingpoint, bool ssbo, bool needsresize)
{
	return new WgpuDataBuffer(mContext, WgpuBufferKind_Data);
}

IHardwareTexture* WgpuRenderDevice::CreateHardwareTexture(int numchannels)
{
	return new WgpuHardwareTexture(mContext, numchannels);
}
