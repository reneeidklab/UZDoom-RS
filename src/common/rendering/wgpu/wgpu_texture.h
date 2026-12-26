/*
** wgpu_texture.h
**
** Textura de hardware do backend wgpu. Os pixels são convertidos para RGBA8
** e enviados ao Rust, que devolve um identificador.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#pragma once

#include <cstdint>
#include <vector>

#include "hw_ihwtexture.h"
#include "uzdoom_renderer_wgpu.h"

class FTexture;

class WgpuHardwareTexture : public IHardwareTexture
{
public:
	explicit WgpuHardwareTexture(WgpuFfiContext* ctx, int numchannels);
	~WgpuHardwareTexture() override;

	void AllocateBuffer(int w, int h, int texelsize) override;
	uint8_t* MapBuffer() override;
	unsigned int CreateTexture(unsigned char* buffer, int w, int h, int texunit, bool mipmap, const char* name) override;

	// Envia a imagem de `tex` para a GPU na primeira vez. Chamado no desenho,
	// porque a engine só cria o objeto e preenche os pixels no momento do uso.
	void EnsureUploaded(FTexture* tex, int translation, int scaleflags);

	// 0 = sem textura na GPU.
	uint32_t GetGpuId() const { return mGpuId; }

private:
	void DestroyGpu();

	WgpuFfiContext* mCtx;
	int mChannels;
	int mTexelSize = 4;
	int mWidth = 0;
	int mHeight = 0;
	uint32_t mGpuId = 0;
	std::vector<uint8_t> mBuffer;
	std::vector<uint8_t> mUpload;
};
