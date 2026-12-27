/*
** wgpu_buffers.h
**
** Buffers do backend wgpu. Cada buffer mantém um espelho na CPU (o contrato
** IBuffer expõe Memory()/Lock()) e uma cópia na GPU, criada pelo Rust.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#pragma once

#include <cstdint>
#include <cstring>
#include <vector>

#include "hwrenderer/data/buffers.h"
#include "uzdoom_renderer_wgpu.h"

class FRenderState;

// Tipos de buffer aceitos por uzrs_buffer_create.
enum WgpuBufferKindId : uint32_t
{
	WgpuBufferKind_Vertex = 0,
	WgpuBufferKind_Index = 1,
	WgpuBufferKind_Data = 2,
};

// Implementação comum. Base é IVertexBuffer, IIndexBuffer ou IDataBuffer.
template<class Base>
class WgpuBufferImpl : public Base
{
public:
	WgpuBufferImpl(WgpuFfiContext* ctx, WgpuBufferKindId kind)
		: mCtx(ctx), mKind(kind)
	{
	}

	~WgpuBufferImpl() override
	{
		DestroyGpu();
	}

	void SetData(size_t size, const void* data, BufferUsageType type) override
	{
		mShadow.assign(size, 0);
		++mWriteGeneration;
		if (data) memcpy(mShadow.data(), data, size);
		Adopt(size);
		CreateGpu(size);
		if (data) GpuWrite(0, size);
	}

	void SetSubData(size_t offset, size_t size, const void* data) override
	{
		if (!data || offset + size > mShadow.size()) return;
		memcpy(mShadow.data() + offset, data, size);
		GpuWrite(offset, size);
	}

	void* Lock(unsigned int size) override
	{
		// Model loaders lock newly created buffers before any SetData call.
		if (size > mShadow.size() || !mGpuId)
		{
			mShadow.resize(size);
			Adopt(size);
			CreateGpu(size);
		}
		return mShadow.data();
	}

	void Unlock() override
	{
		// Escritas diretas no espelho só chegam à GPU ao fim do Lock.
		GpuWrite(0, mShadow.size());
	}

	void Resize(size_t newsize) override
	{
		mShadow.resize(newsize);
		Adopt(newsize);
		CreateGpu(newsize);
		GpuWrite(0, newsize);
	}

	void Upload(size_t start, size_t size) override
	{
		GpuWrite(start, size);
	}

	void Map() override
	{
	}

	void Unmap() override
	{
		// Buffers de dados (viewpoint) são preenchidos via Map()/Memory()/Unmap(),
		// sem chamada explícita a Upload(). Vértices usam Upload() depois do Unmap().
		if (mKind == WgpuBufferKind_Data)
			GpuWrite(0, mShadow.size());
	}

	uint32_t GetGpuId() const
	{
		return mGpuId;
	}

	// Espelho na CPU. O culling de mundo (WgpuRenderState::WorldBounds) lê os vértices e índices daqui.
	const uint8_t* ShadowData() const { return mShadow.data(); }
	size_t ShadowSize() const { return mShadow.size(); }
	// Incrementa a cada escrita de conteúdo: quem guarda cache por intervalo usa isto para invalidar.
	uint64_t WriteGeneration() const { return mWriteGeneration; }

protected:
	void Adopt(size_t size)
	{
		this->buffersize = size;
		this->map = mShadow.empty() ? nullptr : static_cast<void*>(mShadow.data());
	}

	void CreateGpu(size_t size)
	{
		DestroyGpu();
		if (mCtx) mGpuId = uzrs_buffer_create(mCtx, mKind, (uint64_t)size);
	}

	void DestroyGpu()
	{
		if (mGpuId && mCtx) uzrs_buffer_destroy(mCtx, mGpuId);
		mGpuId = 0;
	}

	void GpuWrite(size_t offset, size_t size)
	{
		++mWriteGeneration;
		if (!mGpuId || !mCtx || size == 0 || offset + size > mShadow.size()) return;
		uzrs_buffer_write(mCtx, mGpuId, (uint64_t)offset, mShadow.data() + offset, (uint64_t)size);
	}

	WgpuFfiContext* mCtx;
	WgpuBufferKindId mKind;
	uint32_t mGpuId = 0;
	uint64_t mWriteGeneration = 0;
	std::vector<uint8_t> mShadow;
};

class WgpuVertexBuffer : public WgpuBufferImpl<IVertexBuffer>
{
public:
	using WgpuBufferImpl<IVertexBuffer>::WgpuBufferImpl;
	bool UsesCpuModelInterpolation() const override { return false; }

	// O layout dos vértices é fixo no pipeline 2D (TwoDVertex). O 3D terá o seu.
	void SetFormat(int numBindingPoints, int numAttributes, size_t stride, const FVertexBufferAttribute* attrs) override
	{
		mStride = stride;
	}

	// Passo do vértice informado pela engine (24 = 2D, 32 = FFlatVertex do mundo).
	size_t Stride() const { return mStride; }

private:
	size_t mStride = 0;
};

class WgpuIndexBuffer : public WgpuBufferImpl<IIndexBuffer>
{
public:
	using WgpuBufferImpl<IIndexBuffer>::WgpuBufferImpl;
};

class WgpuDataBuffer : public WgpuBufferImpl<IDataBuffer>
{
public:
	using WgpuBufferImpl<IDataBuffer>::WgpuBufferImpl;

	// Chamado pelo HWViewpointBuffer. A projeção 2D é os 64 primeiros bytes do bloco.
	void BindRange(FRenderState* state, size_t start, size_t length) override;
};
