/*
** wgpu_renderstate.cpp
**
** FRenderState do backend wgpu. Ver wgpu_renderstate.h.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#include <cstring>

#include "wgpu_renderstate.h"
#include "wgpu_buffers.h"
#include "wgpu_texture.h"
#include "hw_material.h"
#include "printf.h"
#include "v_2ddrawer.h"
#include "flatvertices.h"
#include "i_modelvertexbuffer.h"
#include "hwrenderer/data/hw_skydome.h"
#include "hw_lightbuffer.h"
#include "wgpu_buffers.h"

// Diagnóstico temporário: primeiros desenhos e desenhos descartados.
static int wgpuDiagDraws = 0;
static const int WGPU_DIAG_DRAW_LIMIT = 200;

WgpuRenderState::WgpuRenderState(WgpuFfiContext* ctx)
	: mCtx(ctx)
{
	memset(mProjection, 0, sizeof(mProjection));
	memset(mScissor, 0, sizeof(mScissor));
	// FRenderState só define o limiar em Reset(); garantimos um valor válido antes do primeiro desenho.
	mAlphaThreshold = 0.5f;
}

void WgpuRenderState::SetProjection(const uint8_t* bytes)
{
	if (!bytes)
		return;
	memcpy(mProjection, bytes, sizeof(mProjection));
}

void WgpuRenderState::SetViewpointLighting(const uint8_t* bytes, size_t length)
{
	// HWViewpointUniforms: mGlobVis em 224 e mPalLightLevels em 228.
	if (!bytes || length < 232)
		return;
	memcpy(&mGlobVis, bytes + 224, sizeof(float));
	memcpy(&mPalLightLevels, bytes + 228, sizeof(int));
	// Posição da câmera (uCameraPos) em 192..204.
	memcpy(mCameraPos, bytes + 192, sizeof(mCameraPos));
}

static uint32_t GpuIdOf(IBuffer* buffer)
{
	WgpuGpuBufferBase* gpu = dynamic_cast<WgpuGpuBufferBase*>(buffer);
	return gpu ? gpu->GetGpuId() : 0;
}

uint32_t WgpuRenderState::CurrentTextureId()
{
	// mTextureEnabled e mMaterial são membros protegidos de FRenderState.
	if (!mTextureEnabled || !mMaterial.mMaterial)
		return 0;

	MaterialLayerInfo* layerInfo = nullptr;
	IHardwareTexture* layer = mMaterial.mMaterial->GetLayer(0, mMaterial.mTranslation, &layerInfo);
	WgpuHardwareTexture* texture = dynamic_cast<WgpuHardwareTexture*>(layer);
	if (!texture)
		return 0;

	// A engine só cria o objeto de textura; os pixels são enviados aqui, na primeira vez.
	if (texture->GetGpuId() == 0 && layerInfo && layerInfo->layerTexture)
		texture->EnsureUploaded(layerInfo->layerTexture, mMaterial.mTranslation, layerInfo->scaleFlags);

	return texture->GetGpuId();
}

void WgpuRenderState::ClearScreen()
{
	// O limpar do frame acontece em uzrs_wgpu_end_frame.
}

void WgpuRenderState::SyncRenderState()
{
	if (!mCtx)
		return;

	WgpuRenderStateC s{};
	s.depth_test = mDepthTest;
	s.depth_write = mDepthWrite;
	s.depth_func = (uint32_t)mDepthFunc;
	s.alpha_threshold = mAlphaThreshold;

	// Matriz de modelo só vale para modelos; mundo e sprites usam identidade.
	if (mModelMatrixEnabled)
	{
		memcpy(s.model, mModelMatrix.get(), sizeof(s.model));
	}
	else
	{
		memset(s.model, 0, sizeof(s.model));
		s.model[0] = s.model[5] = s.model[10] = s.model[15] = 1.0f;
	}

	// Nível de luz do setor (SetSoftLightLevel); -1 = sem luz de setor.
	s.light_level = mLightParms[3];
	s.glob_vis = mGlobVis;
	s.pal_light = (uint32_t)mPalLightLevels;
	s.vertex_color[0] = mStreamData.uVertexColor.X;
	s.vertex_color[1] = mStreamData.uVertexColor.Y;
	s.vertex_color[2] = mStreamData.uVertexColor.Z;
	s.vertex_color[3] = mStreamData.uVertexColor.W;

	// Luzes dinâmicas: id do buffer de luzes ativo no frame, índice de luz do desenho e cor fixa.
	s.light_buffer = 0;
	if (mLightBuffer)
	{
		if (auto* gpu = dynamic_cast<WgpuGpuBufferBase*>(mLightBuffer->GetBuffer()))
			s.light_buffer = gpu->GetGpuId();
	}
	s.light_index = mLightIndex;
	s.dyn_light[0] = mStreamData.uDynLightColor.X;
	s.dyn_light[1] = mStreamData.uDynLightColor.Y;
	s.dyn_light[2] = mStreamData.uDynLightColor.Z;
	s.camera[0] = mCameraPos[0];
	s.camera[1] = mCameraPos[1];
	s.camera[2] = mCameraPos[2];

	uzrs_set_render_state(mCtx, &s);
}

void WgpuRenderState::Draw(int dt, int index, int count, bool apply)
{
	if (!mCtx || count <= 0 || index < 0 || !mWorldRenderingReady)
		return;
	auto* vertexBuffer = dynamic_cast<WgpuVertexBuffer*>(mVertexBuffer);
	// Céu (FSkyVertex, stride 36): tem pipeline próprio. Antes era descartado aqui.
	if (vertexBuffer && vertexBuffer->Stride() == sizeof(FSkyVertex))
	{
		const uint32_t skyVertices = GpuIdOf(mVertexBuffer);
		if (!skyVertices)
			return;
		SyncRenderState();
		uzrs_draw3d_sky(mCtx, skyVertices, CurrentTextureId(), (uint32_t)index,
			(uint32_t)count, dt == DT_TriangleStrip, mProjection);
		return;
	}
	if (!vertexBuffer || vertexBuffer->Stride() != sizeof(FFlatVertex))
		return;
	const uint32_t vertices = GpuIdOf(mVertexBuffer);
	if (!vertices) return;
	static int wallDiag = 0;
	if (wallDiag < 24)
	{
		Printf("wgpu wall draw: dt=%d vb=%u stride=%zu offset=%d count=%d tex=%u proj=(%.3f %.3f %.3f %.3f)\n",
			dt, vertices, vertexBuffer->Stride(), index, count, CurrentTextureId(),
			mProjection[0], mProjection[5], mProjection[10], mProjection[14]);
		wallDiag++;
	}
	if (dt == DT_Triangles)
	{
		// Lista de triângulos: não é fan nem strip. Antes era tratada como fan e saía geometria errada.
		SyncRenderState();
		uzrs_draw3d_list(mCtx, vertices, CurrentTextureId(), (uint32_t)index, (uint32_t)count, mProjection);
		return;
	}
	SyncRenderState();
	uzrs_draw3d(mCtx, vertices, CurrentTextureId(), (uint32_t)index,
		(uint32_t)count, dt == DT_TriangleStrip, mProjection);
}

void WgpuRenderState::DrawIndexed(int dt, int index, int count, bool apply)
{
	if ((dt != DT_Triangles && dt != DT_Lines) || !mCtx || index < 0 || count <= 0)
		return;

	auto* vertexBuffer = dynamic_cast<WgpuVertexBuffer*>(mVertexBuffer);
	if (!vertexBuffer)
	{
		mSkipped3D++;
		return;
	}

	const uint32_t vertices = GpuIdOf(mVertexBuffer);
	const uint32_t indices = GpuIdOf(mIndexBuffer);
	const uint32_t texture = CurrentTextureId();

	if (wgpuDiagDraws < WGPU_DIAG_DRAW_LIMIT)
	{
		Printf("wgpu diag: draw vb=%u ib=%u tex=%u index=%d count=%d base=%d scissor=%d proj[0]=%.4f proj[5]=%.4f proj[12]=%.2f proj[13]=%.2f\n",
			vertices, indices, texture, index, count, (int)mVertexOffsets[0], (int)mScissorEnabled,
			mProjection[0], mProjection[5], mProjection[12], mProjection[13]);
		wgpuDiagDraws++;
	}

	if (!vertices || !indices)
		return;
	if (dt == DT_Lines)
	{
		// Automapa: linhas 2D. Não tem caminho 3D; antes eram descartadas no início.
		if (vertexBuffer->Stride() == sizeof(F2DDrawer::TwoDVertex))
		{
			uzrs_draw2d_lines_indexed(mCtx, vertices, indices, texture, (uint32_t)index,
				(uint32_t)count, (int32_t)mVertexOffsets[0],
				mScissorEnabled ? mScissor : nullptr, mProjection);
		}
		return;
	}
	SyncRenderState();
	if (vertexBuffer->Stride() == sizeof(FFlatVertex))
	{
		// The WGPU world pipeline is not enabled until its depth/state setup is
		// complete.  Do not touch the 3D submission path during map startup.
		if (!mWorldRenderingReady)
		{
			mSkipped3D++;
			return;
		}
		uzrs_draw3d_indexed(mCtx, vertices, indices, texture, (uint32_t)index,
			(uint32_t)count, 0, mProjection);
		return;
	}
	if (vertexBuffer->Stride() == sizeof(FModelVertex))
	{
		if (!mWorldRenderingReady || !indices)
		{
			mSkipped3D++;
			return;
		}
		uzrs_draw3d_model_indexed(mCtx, vertices, indices, texture, (uint32_t)index,
			(uint32_t)count, mVertexOffsets[0], mProjection);
		return;
	}
	if (vertexBuffer->Stride() != sizeof(F2DDrawer::TwoDVertex))
	{
		mSkipped3D++;
		return;
	}

	const int32_t* scissor = mScissorEnabled ? mScissor : nullptr;

	uzrs_draw2d_indexed(mCtx,
		vertices,
		indices,
		texture,
		(uint32_t)index,
		(uint32_t)count,
		(int32_t)mVertexOffsets[0],
		scissor,
		0u, // alpha; o aditivo entra quando o mRenderStyle for traduzido
		mProjection);
}

bool WgpuRenderState::SetDepthClamp(bool on)
{
	return false;
}

void WgpuRenderState::SetDepthMask(bool on)
{
	mDepthWrite = on;
}

void WgpuRenderState::SetDepthFunc(int func)
{
	mDepthFunc = func;
}

void WgpuRenderState::SetDepthRange(float min, float max)
{
}

void WgpuRenderState::SetColorMask(bool r, bool g, bool b, bool a)
{
}

void WgpuRenderState::SetStencil(int offs, int op, int flags)
{
}

void WgpuRenderState::SetCulling(int mode)
{
}

void WgpuRenderState::EnableClipDistance(int num, bool state)
{
}

void WgpuRenderState::Clear(int targets)
{
}

void WgpuRenderState::EnableStencil(bool on)
{
}

void WgpuRenderState::SetScissor(int x, int y, int w, int h)
{
	// O 2D passa (-1, -1, -1, -1) para desligar o scissor.
	mScissorEnabled = (w >= 0 && h >= 0);
	if (mScissorEnabled)
	{
		mScissor[0] = x;
		mScissor[1] = y;
		mScissor[2] = w;
		mScissor[3] = h;
	}
}

void WgpuRenderState::SetViewport(int x, int y, int w, int h)
{
	// A projeção 2D já cobre o viewport; o 3D terá o seu.
}

void WgpuRenderState::EnableDepthTest(bool on)
{
	mDepthTest = on;
}

void WgpuRenderState::EnableMultisampling(bool on)
{
}

void WgpuRenderState::EnableLineSmooth(bool on)
{
}

void WgpuRenderState::EnableDrawBuffers(int count, bool apply)
{
}
