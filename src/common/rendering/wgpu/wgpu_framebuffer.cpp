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
#include "r_videoscale.h"
#include "v_draw.h"
#include "v_2ddrawer.h"
#include "flatvertices.h"
#include "hw_skydome.h"
#include "hw_lightbuffer.h"
#include "hw_bonebuffer.h"
#include "hw_viewpointbuffer.h"
#include "hw_cvars.h"
#include "hwrenderer/postprocessing/hw_postprocess_cvars.h"
#include "printf.h"

CVAR(Bool, r_wgpu_debug, false, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)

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
	delete mSkyData;
	mSkyData = nullptr;
	delete mLights;
	mLights = nullptr;
	delete mBones;
	mBones = nullptr;
	mContext = nullptr;
}

void WgpuRenderDevice::InitializeState()
{
	if (!mContext)
		return;
	// Calcula mOutputLetterbox, mScreenViewport e mGameScreenWidth/Height.
	// Sem isso, ScaleCoordsFromWindow e ScreenToWindowX dividem por zero/lixo.
	SetViewportRects(nullptr);

	// Os buffers de vértice e de viewpoint são criados aqui. O caminho wgpu
	// compartilha esses objetos entre o 2D e o futuro pipeline 3D.
	// Use the same pipeline count as the common renderer.  A hard-coded
	// single pipeline can leave the viewpoint buffer out of sync when the
	// engine rotates its per-frame buffers while entering a new map.
	const int pipelineCount = clamp(screen->mPipelineNbr, 1, HW_MAX_PIPELINE_BUFFERS);
	if (!mVertexData)
		mVertexData = new FFlatVertexBuffer(GetWidth(), GetHeight(), pipelineCount);
	// These buffers are also required by the common map/3D setup, even while
	// WGPU is still rendering only the 2D path. Leaving them null makes the
	// first MAPxx initialization dereference a null renderer resource.
	if (!mSkyData)
		mSkyData = new FSkyVertexBuffer;
	if (!mLights)
		mLights = new FLightBuffer(pipelineCount);
	mRenderState.SetLightBuffer(mLights);
	if (!mBones)
		mBones = new BoneBuffer(pipelineCount);
	if (!mViewpoints)
		mViewpoints = new HWViewpointBuffer(pipelineCount);
	// The WGPU world pipeline accepts FFlatVertex (position + UV) and is now
	// initialized before the first map frame. Keep world submissions enabled;
	// the render pass currently has no depth attachment, so ordering is still
	// a follow-up, but the map and its sprites can be drawn and played.
	mRenderState.SetWorldRenderingReady(true);
}

void WgpuRenderDevice::BeginFrame()
{
	SetViewportRects(nullptr);
	if (mViewpoints != nullptr)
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
	uzrs_wgpu_set_debug(r_wgpu_debug);

	// O BoneBuffer escreve as matrizes direto no espelho da CPU (UploadBones, sem Map/Unmap).
	// Sobe para a GPU só o trecho usado neste frame, antes de executar os comandos.
	if (mBones)
	{
		if (IDataBuffer* bones = mBones->GetBuffer())
			bones->Upload(0, (size_t)mBones->GetCurrentIndex() * 16 * sizeof(float));
	}
	const auto& box = mOutputLetterbox;
	uzrs_wgpu_set_render_size(mContext, (uint32_t)GetWidth(), (uint32_t)GetHeight(),
		box.left, box.top, (uint32_t)max(0, box.width), (uint32_t)max(0, box.height), ViewportLinearScale());
	// Use the same color controls and limits as the OpenGL present shader.
	uzrs_wgpu_set_video_settings(mContext, 1.f / clamp<float>(vid_gamma, 0.1f, 4.f),
		clamp<float>(vid_contrast, 0.1f, 3.f), clamp<float>(vid_saturation, -15.f, 15.f),
		clamp<float>(vid_i_blackpoint, 0.f, 1.f), clamp<float>(vid_i_whitepoint, 0.f, 5.f),
		int(gl_satformula), int(gl_texture_filter));

	// A engine só monta a lista 2D em twod e chama Update(). Quem desenha é o
	// backend: o GL faz isso no Flush(). Então executamos o Draw2D aqui.
	if (twod)
		Draw2D();

	auto clamp01 = [](float v) { return v < 0.f ? 0.f : (v > 1.f ? 1.f : v); };

	if (r_wgpu_debug && wgpuDiagFrame % WGPU_DIAG_EVERY == 0)
	{
		uint32_t stats[3] = { 0, 0, 0 };
		uzrs_wgpu_debug_stats(mContext, stats);
		Printf("wgpu diag: frame %d Update: pending=%u textures=%u buffers=%u client=%dx%d render=%dx%d twod_cmds=%d\n",
			wgpuDiagFrame, stats[0], stats[1], stats[2], w, h, GetWidth(), GetHeight(), twod ? twod->DrawCount() : 0);
	}
	wgpuDiagFrame++;

	uzrs_wgpu_end_frame(mContext,
		(double)clamp01(mSceneClearColor[0]),
		(double)clamp01(mSceneClearColor[1]),
		(double)clamp01(mSceneClearColor[2]),
		(double)clamp01(mSceneClearColor[3]));

	if (r_wgpu_debug && (wgpuDiagFrame - 1) % WGPU_DIAG_EVERY == 0)
	{
		WgpuRenderStats stats{};
		if (uzrs_render_stats(mContext, &stats))
			Printf("wgpu render: commands=%llu draws=%llu pipelines=%llu instances=%llu buffer_writes=%llu\n",
				(unsigned long long)stats.commands, (unsigned long long)stats.draws,
				(unsigned long long)stats.pipeline_changes, (unsigned long long)stats.instances,
				(unsigned long long)stats.buffer_writes);
	}

	// Os desenhos deste frame já foram enviados; sem limpar, se acumulariam.
	if (twod)
		twod->Clear();
	Super::Update();
}

void WgpuRenderDevice::Draw2D()
{
	if (!twod || !mContext)
		return;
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
