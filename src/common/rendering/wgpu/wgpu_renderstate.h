/*
** wgpu_renderstate.h
**
** FRenderState do backend wgpu. Os setters não virtuais (cor, material, estilo,
** buffers) são herdados e guardados pela engine. Aqui ficam os métodos que
** traduzem o estado em comandos do Rust.
**
** Stencil, máscara de cor, depth range e recortes seguem a semântica do backend GL
** (gl_renderstate.cpp): ver os comentários em cada método.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#pragma once

#include <cstdint>
#include <cstddef>
#include <map>
#include <tuple>

#include "hw_renderstate.h"
#include "uzdoom_renderer_wgpu.h"

class FLightBuffer;
class WgpuVertexBuffer;
class WgpuIndexBuffer;

class WgpuRenderState final : public FRenderState
{
public:
	explicit WgpuRenderState(WgpuFfiContext* ctx);
	void SetWorldRenderingReady(bool ready) { mWorldRenderingReady = ready; }

	// Recebe o bloco de projeção e view (duas mat4x4, 128 bytes) de um bloco de viewpoint.
	void SetProjection(const uint8_t* bytes);
	// Lê uGlobVis, uPalLightLevels, uCameraPos, uClipLine e uClipHeight(+Direction) do bloco de viewpoint.
	void SetViewpointLighting(const uint8_t* bytes, size_t length);
	// Buffer de luzes da engine (FLightBuffer). O id da GPU sai do buffer ativo do frame.
	void SetLightBuffer(FLightBuffer* lights) { mLightBuffer = lights; }

	// Draw commands
	void ClearScreen() override;
	void Draw(int dt, int index, int count, bool apply = true) override;
	void DrawIndexed(int dt, int index, int count, bool apply = true) override;

	// Estado imediato. Enviado ao Rust junto com cada desenho 3D.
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
	// Envia ao Rust o estado 3D atual antes de um desenho (só quando algo mudou).
	void SyncRenderState();
	// Empacota o RenderStyle atual no formato de RenderState3D::blend (ver draw2d.rs).
	uint32_t PackBlend() const;
	// Caixa dos vértices de um intervalo de índices (FFlatVertex), com cache por geração dos buffers.
	bool CachedWorldBox(WgpuVertexBuffer* vb, WgpuIndexBuffer* ib, uint32_t index, uint32_t count, float* outMin, float* outMax);
	static bool WorldBounds(WgpuVertexBuffer* vb, WgpuIndexBuffer* ib, uint32_t index, uint32_t count, float* outMin, float* outMax);

	WgpuFfiContext* mCtx;
	float mProjection[32];
	int mScissor[4];
	bool mScissorEnabled = false;
	// Desenhos descartados por falta de pipeline ou de buffer (diagnóstico).
	uint32_t mSkipped3D = 0;
	bool mWorldRenderingReady = false;
	// Estado de profundidade e alpha, aplicado pelos setters da engine.
	bool mDepthTest = true;
	bool mDepthWrite = true;
	int mDepthFunc = 0; // EDepthFunc: 0 Less, 1 LEqual, 2 Always
	// glDepthRange(1,1): a profundidade do desenho vira 1.0.
	bool mDepthFar = false;
	// Stencil: glStencilFunc(GL_EQUAL, screen->stencilValue + offs) e glStencilOp(KEEP, KEEP, op).
	// Depois do primeiro SetStencil, o teste fica ativo, como no GL.
	bool mStencilTest = false;
	int mStencilOp = 0;       // SOP_Keep, SOP_Increment ou SOP_Decrement
	uint32_t mStencilRef = 0;
	// Máscara de cor: bits 1 = R, 2 = G, 4 = B, 8 = A.
	int mColorMask = 15;
	float mGlobVis = 1.0f;
	int mPalLightLevels = 0;
	// Recortes do viewpoint (HWViewpointUniforms): altura do plano, direção e linha de clipe.
	float mClipHeight = 0.0f;
	float mClipHeightDirection = 0.0f;
	float mClipLine[4] = { -10000000.0f, 0.0f, 0.0f, 0.0f };
	FLightBuffer* mLightBuffer = nullptr;
	float mCameraPos[3] = { 0.0f, 0.0f, 0.0f };
	// Último estado enviado ao Rust. Evita a chamada FFI quando nada mudou.
	WgpuRenderStateC mLastSynced{};
	bool mSyncValid = false;

	// Caixas de intervalos do mundo. Chave: buffers, índices e gerações de escrita.
	struct WorldBox { bool valid = false; float min[3] = {}; float max[3] = {}; };
	using WorldBoxKey = std::tuple<uint32_t, uint32_t, uint32_t, uint32_t, uint64_t, uint64_t>;
	std::map<WorldBoxKey, WorldBox> mWorldBoxes;
};
