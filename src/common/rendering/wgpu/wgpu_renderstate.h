/*
** wgpu_renderstate.h
**
** FRenderState do backend wgpu. Os setters não virtuais (cor, material, estilo,
** buffers) são herdados e guardados pela engine. Aqui ficam os métodos que
** traduzem o estado em comandos do Rust.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#pragma once

#include <cstdint>
#include <cstddef>

#include "hw_renderstate.h"
#include "uzdoom_renderer_wgpu.h"

class FLightBuffer;

class WgpuRenderState final : public FRenderState
{
public:
	explicit WgpuRenderState(WgpuFfiContext* ctx);
	void SetWorldRenderingReady(bool ready) { mWorldRenderingReady = ready; }

	// Recebe o bloco de projeção e view (duas mat4x4, 128 bytes) de um bloco de viewpoint.
	void SetProjection(const uint8_t* bytes);
	// Lê uGlobVis e uPalLightLevels do bloco de viewpoint (offsets 224 e 228).
	void SetViewpointLighting(const uint8_t* bytes, size_t length);
	// Buffer de luzes da engine (FLightBuffer). O id da GPU sai do buffer ativo do frame.
	void SetLightBuffer(FLightBuffer* lights) { mLightBuffer = lights; }

	// Draw commands
	void ClearScreen() override;
	void Draw(int dt, int index, int count, bool apply = true) override;
	void DrawIndexed(int dt, int index, int count, bool apply = true) override;

	// Estado imediato. Sem efeito nesta etapa (2D só usa triângulos sem profundidade).
	bool SetDepthClamp(bool on) override;
	void SetDepthMask(bool on) override;
	void SetDepthFunc(int func) override;
	void SetDepthRange(float min, float max) override;
	void SetColorMask(bool r, bool g, bool b, bool a) override;
	void SetStencil(int offs, int op, int flags = -1) override;
	void SetCulling(int mode) override;
	void EnableClipDistance(int num, bool state) override;
	void Clear(int targets) override;
	void EnableStencil(bool on) override;
	void SetScissor(int x, int y, int w, int h) override;
	void SetViewport(int x, int y, int w, int h) override;
	void EnableDepthTest(bool on) override;
	void EnableMultisampling(bool on) override;
	void EnableLineSmooth(bool on) override;
	void EnableDrawBuffers(int count, bool apply = false) override;

private:
	uint32_t CurrentTextureId();
	// Envia ao Rust o estado de profundidade e alpha atuais antes de um desenho 3D.
	void SyncRenderState();

	WgpuFfiContext* mCtx;
	float mProjection[32];
	int mScissor[4];
	bool mScissorEnabled = false;
	// Mantido para diagnóstico: o backend ainda não possui um pipeline 3D
	// nativo para cada formato de vértice da engine. Descartar explicitamente
	// esses draws evita enviar um layout 40-byte para o pipeline 2D.
	uint32_t mSkipped3D = 0;
	bool mWorldRenderingReady = false;
	// Estado de profundidade e alpha, aplicado pelos setters da engine.
	bool mDepthTest = true;
	bool mDepthWrite = true;
	int mDepthFunc = 0; // EDepthFunc: 0 Less, 1 LEqual, 2 Always
	float mGlobVis = 1.0f;
	int mPalLightLevels = 0;
	FLightBuffer* mLightBuffer = nullptr;
	float mCameraPos[3] = { 0.0f, 0.0f, 0.0f };
	// Último estado enviado ao Rust. Evita a chamada FFI quando nada mudou.
	WgpuRenderStateC mLastSynced{};
	bool mSyncValid = false;
};
