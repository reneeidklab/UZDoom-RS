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

#include <algorithm>
#include <cstring>
#include <limits>

#include "wgpu_renderstate.h"
#include "wgpu_buffers.h"
#include "wgpu_texture.h"
#include "hw_material.h"
#include "printf.h"
#include "v_2ddrawer.h"
#include "v_video.h"
#include "flatvertices.h"
#include "hw_bonebuffer.h"
#include "i_modelvertexbuffer.h"
#include "hwrenderer/data/hw_skydome.h"
#include "hw_lightbuffer.h"
#include "wgpu_buffers.h"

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
	// HWViewpointUniforms (hw_viewpointuniforms.h), offsets em bytes:
	// uCameraPos 192, mClipLine 208, mGlobVis 224, mPalLightLevels 228,
	// mClipHeight 236, mClipHeightDirection 240.
	if (!bytes || length < 244)
		return;
	memcpy(mCameraPos, bytes + 192, sizeof(mCameraPos));
	memcpy(mClipLine, bytes + 208, sizeof(mClipLine));
	memcpy(&mGlobVis, bytes + 224, sizeof(float));
	memcpy(&mPalLightLevels, bytes + 228, sizeof(int));
	memcpy(&mClipHeight, bytes + 236, sizeof(float));
	memcpy(&mClipHeightDirection, bytes + 240, sizeof(float));
}

uint32_t WgpuRenderState::CurrentTextureId()
{
	// mTextureEnabled e mMaterial são membros protegidos de FRenderState.
	if (!mTextureEnabled || !mMaterial.mMaterial)
		return 0;

	MaterialLayerInfo* layerInfo = nullptr;
	IHardwareTexture* layer = mMaterial.mMaterial->GetLayer(0, mMaterial.mTranslation, &layerInfo);
	WgpuHardwareTexture* texture = static_cast<WgpuHardwareTexture*>(layer);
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
	// Layer order: normal, metallic, roughness, AO, specular, bright, glow, detail.
	if (mTextureEnabled && mMaterial.mMaterial && mTextureMode != TM_STENCIL)
	{
		auto *mat = mMaterial.mMaterial;
		const int shader = mat->GetShaderIndex();
		int next = 1;
		auto upload = [&](int slot, int layer)
		{
			if (layer >= mat->NumLayers()) return false;
			MaterialLayerInfo *info = nullptr;
			auto *gpu = static_cast<WgpuHardwareTexture*>(mat->GetLayer(layer, 0, &info));
			if (!gpu || !info || !info->layerTexture) return false;
			gpu->EnsureUploaded(info->layerTexture, 0, info->scaleFlags);
			s.material_layers[slot] = gpu->GetGpuId();
			return s.material_layers[slot] != 0;
		};
		if (shader == SHADER_Specular)
		{
			if (upload(0, next++)) s.material_flags |= 1;
			if (upload(4, next++)) s.material_flags |= 2;
			s.glossiness = mat->Source()->GetGlossiness();
			s.specular_level = mat->Source()->GetSpecularLevel();
		}
		else if (shader == SHADER_PBR)
		{
			if (upload(0, next++)) s.material_flags |= 1;
			if (upload(1, next++)) s.material_flags |= 4;
			if (upload(2, next++)) s.material_flags |= 4;
			if (upload(3, next++)) s.material_flags |= 4;
		}
		const int flags = GetTextureModeAndFlags(TM_NORMAL);
		if ((flags & TEXF_Brightmap) && upload(5, next)) s.material_flags |= 8;
		++next;
		if ((flags & TEXF_Detailmap) && upload(7, next))
		{
			s.material_flags |= 32;
			const auto scale = mat->GetDetailScale();
			s.detail_scale[0] = scale.X;
			s.detail_scale[1] = scale.Y;
		}
		++next;
		if ((flags & TEXF_Glowmap) && upload(6, next)) s.material_flags |= 16;
	}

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
	s.light_level = mTextureMode == TM_STENCIL ? -2.f : mLightParms[3];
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
		if (auto* gpu = static_cast<WgpuDataBuffer*>(mLightBuffer->GetBuffer()))
			s.light_buffer = gpu->GetGpuId();
	}
	s.light_index = mLightIndex;
	s.dyn_light[0] = mStreamData.uDynLightColor.X;
	s.dyn_light[1] = mStreamData.uDynLightColor.Y;
	s.dyn_light[2] = mStreamData.uDynLightColor.Z;
	s.camera[0] = mCameraPos[0];
	s.camera[1] = mCameraPos[1];
	s.camera[2] = mCameraPos[2];

	// Stencil, máscara de cor e profundidade forçada.
	s.stencil_test = mStencilTest;
	s.stencil_op = (uint32_t)mStencilOp;
	s.stencil_ref = mStencilRef;
	s.color_mask = (uint32_t)mColorMask;
	s.depth_far = mDepthFar;

	// Blend do render style (RenderStyle do GL), igual a ApplyBlendMode.
	s.blend = PackBlend();

	// Skinning: base de ossos do desenho (uBoneIndexBase) e o buffer de ossos deste frame.
	// O BoneBuffer escreve no espelho da CPU, então o id é o da GPU do buffer atual.
	s.bone_base = mBoneIndexBase;
	s.bone_buffer = 0;
	if (screen && screen->mBones)
	{
		if (auto* gpu = static_cast<WgpuDataBuffer*>(screen->mBones->GetBuffer()))
			s.bone_buffer = gpu->GetGpuId();
	}

	// Recortes: faixa de translucidez (uClipSplit), plano de altura e linha de portal.
	s.clip_split[0] = mClipSplit[0];
	s.clip_split[1] = mClipSplit[1];
	s.clip_height[0] = mClipHeight;
	s.clip_height[1] = mClipHeightDirection;
	memcpy(s.clip_line, mClipLine, sizeof(s.clip_line));

	if (mSyncValid && memcmp(&s, &mLastSynced, sizeof(s)) == 0)
		return;
	mLastSynced = s;
	mSyncValid = true;
	uzrs_set_render_state(mCtx, &s);
}

// Caixa dos vértices referenciados por indices[index .. index + count). Falso se o intervalo não
// pode ser medido: falta espelho na CPU, o intervalo sai do buffer ou aponta para um vértice inexistente.
bool WgpuRenderState::WorldBounds(WgpuVertexBuffer* vb, WgpuIndexBuffer* ib, uint32_t index, uint32_t count, float* outMin, float* outMax)
{
	if (!vb || !ib || count == 0)
		return false;
	const uint8_t* vdata = vb->ShadowData();
	const uint8_t* idata = ib->ShadowData();
	if (!vdata || !idata)
		return false;
	const uint64_t vertexCount = vb->ShadowSize() / sizeof(FFlatVertex);
	// Índices são uint32 (4 bytes), como no pipeline do Rust.
	if (((uint64_t)index + count) * sizeof(uint32_t) > ib->ShadowSize())
		return false;

	for (int k = 0; k < 3; k++)
	{
		outMin[k] = std::numeric_limits<float>::max();
		outMax[k] = -std::numeric_limits<float>::max();
	}
	for (uint64_t i = index; i < (uint64_t)index + count; i++)
	{
		uint32_t v;
		memcpy(&v, idata + i * sizeof(uint32_t), sizeof(v));
		if (v >= vertexCount)
			return false;
		// FFlatVertex: posição nos três primeiros floats, no mesmo espaço que o shader usa.
		float pos[3];
		memcpy(pos, vdata + (size_t)v * sizeof(FFlatVertex), sizeof(pos));
		for (int k = 0; k < 3; k++)
		{
			outMin[k] = std::min(outMin[k], pos[k]);
			outMax[k] = std::max(outMax[k], pos[k]);
		}
	}
	return true;
}

// Mesma medida, com cache. A chave inclui as gerações de escrita dos dois buffers, então
// qualquer atualização de conteúdo gera uma nova medida.
bool WgpuRenderState::CachedWorldBox(WgpuVertexBuffer* vb, WgpuIndexBuffer* ib, uint32_t index, uint32_t count, float* outMin, float* outMax)
{
	if (!vb || !ib)
		return false;
	const WorldBoxKey key(vb->GetGpuId(), ib->GetGpuId(), index, count, vb->WriteGeneration(), ib->WriteGeneration());
	auto it = mWorldBoxes.find(key);
	if (it == mWorldBoxes.end())
	{
		// O cache cresce com os intervalos desenhados. Limite simples: recomeça ao passar do teto.
		if (mWorldBoxes.size() >= 8192)
			mWorldBoxes.clear();
		WorldBox box;
		box.valid = WorldBounds(vb, ib, index, count, box.min, box.max);
		it = mWorldBoxes.emplace(key, box).first;
	}
	if (!it->second.valid)
		return false;
	memcpy(outMin, it->second.min, sizeof(it->second.min));
	memcpy(outMax, it->second.max, sizeof(it->second.max));
	return true;
}

void WgpuRenderState::Draw(int dt, int index, int count, bool apply)
{
	if (!mCtx || count <= 0 || index < 0 || !mWorldRenderingReady)
		return;
	auto* vertexBuffer = static_cast<WgpuVertexBuffer*>(mVertexBuffer);
	// OBJ e outros modelos podem usar listas de triângulos sem index buffer.
	if (vertexBuffer && vertexBuffer->Stride() == sizeof(FModelVertex) && dt == DT_Triangles)
	{
		const uint32_t vertices = vertexBuffer->GetGpuId();
		if (!vertices) return;
		SyncRenderState();
		uzrs_draw3d_model_arrays(mCtx, vertices, CurrentTextureId(),
			mVertexOffsets[0] + index, mVertexOffsets[1] + index, (uint32_t)count,
			GetInterpolationFactor(), mProjection);
		return;
	}
	// Céu (FSkyVertex, stride 36): tem pipeline próprio. Antes era descartado aqui.
	if (vertexBuffer && vertexBuffer->Stride() == sizeof(FSkyVertex))
	{
		const uint32_t skyVertices = vertexBuffer->GetGpuId();
		if (!skyVertices)
			return;
		SyncRenderState();
		uzrs_draw3d_sky(mCtx, skyVertices, CurrentTextureId(), (uint32_t)index,
			(uint32_t)count, dt == DT_TriangleStrip, mProjection);
		return;
	}
	if (!vertexBuffer || vertexBuffer->Stride() != sizeof(FFlatVertex))
		return;
	const uint32_t vertices = vertexBuffer->GetGpuId();
	if (!vertices) return;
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

	auto* vertexBuffer = static_cast<WgpuVertexBuffer*>(mVertexBuffer);
	if (!vertexBuffer)
	{
		mSkipped3D++;
		return;
	}

	const uint32_t vertices = vertexBuffer->GetGpuId();
	const uint32_t indices = mIndexBuffer ? static_cast<WgpuIndexBuffer*>(mIndexBuffer)->GetGpuId() : 0;
	const uint32_t texture = CurrentTextureId();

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
		// O pipeline do mundo só é usado depois da inicialização do mapa.
		if (!mWorldRenderingReady)
		{
			mSkipped3D++;
			return;
		}
		float bmin[3], bmax[3];
		if (CachedWorldBox(vertexBuffer, static_cast<WgpuIndexBuffer*>(mIndexBuffer), (uint32_t)index, (uint32_t)count, bmin, bmax))
		{
			const float bounds[6] = { bmin[0], bmin[1], bmin[2], bmax[0], bmax[1], bmax[2] };
			uzrs_draw3d_indexed_bounded(mCtx, vertices, indices, texture, (uint32_t)index,
				(uint32_t)count, 0, mProjection, bounds);
		}
		else
		{
			uzrs_draw3d_indexed(mCtx, vertices, indices, texture, (uint32_t)index,
				(uint32_t)count, 0, mProjection);
		}
		return;
	}
	if (vertexBuffer->Stride() == sizeof(FModelVertex))
	{
		if (!mWorldRenderingReady || !indices)
		{
			mSkipped3D++;
			return;
		}
		uzrs_draw3d_model_frame_indexed(mCtx, vertices, indices, texture, (uint32_t)index,
			(uint32_t)count, mVertexOffsets[0], mVertexOffsets[1], GetInterpolationFactor(), mProjection);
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
	// O GL usa (1,1) para desenhar na profundidade mais distante (base dos portais e espelhos).
	mDepthFar = (min >= 1.0f && max >= 1.0f);
}

void WgpuRenderState::SetColorMask(bool r, bool g, bool b, bool a)
{
	mColorMask = (r ? 1 : 0) | (g ? 2 : 0) | (b ? 4 : 0) | (a ? 8 : 0);
}

// Igual ao GL: glStencilFunc(GL_EQUAL, screen->stencilValue + offs, ~0) e glStencilOp(KEEP, KEEP, op).
// O valor de referência é capturado aqui, no momento da chamada, como no GL.
void WgpuRenderState::SetStencil(int offs, int op, int flags)
{
	mStencilTest = true;
	mStencilOp = op;
	mStencilRef = (uint32_t)(screen->stencilValue + offs);
	if (flags != -1)
	{
		// SF_ColorMaskOff e SF_DepthMaskOff, como no GL.
		mColorMask = (flags & SF_ColorMaskOff) ? 0 : 15;
		mDepthWrite = !(flags & SF_DepthMaskOff);
	}
}

void WgpuRenderState::SetCulling(int mode)
{
	// Sem efeito por enquanto. O GL usa culling só nos modelos (espelhos invertem a ordem
	// de faces). Ligar culling no wgpu depende da convenção de enrolamento validada no backend.
}

void WgpuRenderState::EnableClipDistance(int num, bool state)
{
	// Sem efeito: o wgpu não tem clip distances. Os planos de recorte chegam pelo viewpoint
	// (mClipHeight, mClipLine, uClipSplit) e são aplicados por descarte no fragment shader.
}

void WgpuRenderState::Clear(int targets)
{
	// Limpeza no meio do frame: vira um comando (triângulo de tela cheia) na ordem certa.
	const uint32_t bits = ((targets & CT_Depth) ? 1u : 0u) | ((targets & CT_Stencil) ? 2u : 0u);
	if (!mCtx || !mWorldRenderingReady || bits == 0)
		return;
	SyncRenderState();
	uzrs_draw3d_clear(mCtx, bits);
}

void WgpuRenderState::EnableStencil(bool on)
{
	// Sempre ligado no 3D. O teste só fica ativo depois do primeiro SetStencil (ver SetStencil).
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

// Empacota o RenderStyle no formato de RenderState3D::blend. Mesma tabela do GL
// (FGLRenderState::ApplyBlendMode): fatores pelo índice de blendstyles (módulo 10, o tamanho da
// tabela), operações 1 = Add, 2 = Subtract, 3 = ReverseSubtract. Qualquer outra operação é o
// estilo fuzz do GL, que usa DST_COLOR (6) e ONE_MINUS_SRC_ALPHA (3) com Add.
uint32_t WgpuRenderState::PackBlend() const
{
	const int styleAlphaMax = 10;
	int src = mRenderStyle.SrcAlpha % styleAlphaMax;
	int dst = mRenderStyle.DestAlpha % styleAlphaMax;
	const int op = mRenderStyle.BlendOp & 15;
	uint32_t blendOp = 1; // Add
	if (op == 2) blendOp = 2;
	else if (op == 3) blendOp = 3;
	else if (op != 1)
	{
		src = 6; // GL_DST_COLOR
		dst = 3; // GL_ONE_MINUS_SRC_ALPHA
	}
	return (uint32_t)src | ((uint32_t)dst << 8) | (blendOp << 16);
}

void WgpuRenderState::EnableDrawBuffers(int count, bool apply)
{
}
