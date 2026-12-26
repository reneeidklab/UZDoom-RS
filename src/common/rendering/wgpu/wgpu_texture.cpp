/*
** wgpu_texture.cpp
**
** Textura de hardware do backend wgpu. Ver wgpu_texture.h.
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#include "wgpu_texture.h"
#include "textures.h"

WgpuHardwareTexture::WgpuHardwareTexture(WgpuFfiContext* ctx, int numchannels)
	: mCtx(ctx), mChannels(numchannels)
{
}

WgpuHardwareTexture::~WgpuHardwareTexture()
{
	DestroyGpu();
}

void WgpuHardwareTexture::DestroyGpu()
{
	if (mGpuId && mCtx) uzrs_texture_destroy(mCtx, mGpuId);
	mGpuId = 0;
}

void WgpuHardwareTexture::AllocateBuffer(int w, int h, int texelsize)
{
	mWidth = w;
	mHeight = h;
	mTexelSize = texelsize > 0 ? texelsize : 4;
	mBuffer.assign((size_t)w * (size_t)h * (size_t)mTexelSize, 0);

	// Largura em texels, como os demais backends.
	bufferpitch = w;
}

uint8_t* WgpuHardwareTexture::MapBuffer()
{
	return mBuffer.data();
}

void WgpuHardwareTexture::EnsureUploaded(FTexture* tex, int translation, int scaleflags)
{
	if (mGpuId || !tex || !mCtx)
		return;

	// Um canal = índice de paleta (1 byte); quatro = BGRA (4 bytes).
	mTexelSize = mChannels == 1 ? 1 : 4;

	// WGPU always consumes RGBA8.  Ask the engine to expand palette/indexed
	// textures and apply translation/colormap before uploading; sending the
	// raw index byte as RGBA makes palette index 0 transparent/black and makes
	// walls appear missing.
	FTextureBuffer pixels = tex->CreateTexBuffer(translation, scaleflags | CTF_ProcessData);
	if (!pixels.mBuffer || pixels.mWidth <= 0 || pixels.mHeight <= 0)
		return;

	CreateTexture(pixels.mBuffer, pixels.mWidth, pixels.mHeight, 0, true, "wgpu texture");
}

unsigned int WgpuHardwareTexture::CreateTexture(unsigned char* buffer, int w, int h, int texunit, bool mipmap, const char* name)
{
	const uint8_t* src = buffer ? buffer : mBuffer.data();
	if (!src || w <= 0 || h <= 0 || !mCtx)
		return 0;

	const size_t texels = (size_t)w * (size_t)h;
	const size_t texelSize = (size_t)(mTexelSize > 0 ? mTexelSize : 4);

	std::vector<uint8_t> rgba(texels * 4);
	for (size_t i = 0; i < texels; i++)
	{
		const uint8_t* p = src + i * texelSize;
		uint8_t* d = &rgba[i * 4];
		if (texelSize >= 4)
		{
			// A engine entrega BGRA (GetBgraBitmap); o wgpu usa RGBA.
			d[0] = p[2];
			d[1] = p[1];
			d[2] = p[0];
			d[3] = p[3];
		}
		else if (texelSize == 3)
		{
			d[0] = p[2];
			d[1] = p[1];
			d[2] = p[0];
			d[3] = 255;
		}
		else
		{
			// Um canal: replicado, para que .r, .a e o cinza funcionem.
			// Texturas indexadas (paleta) ainda não são traduzidas para cor.
			d[0] = d[1] = d[2] = d[3] = p[0];
		}
	}

	DestroyGpu();
	mGpuId = uzrs_texture_create(mCtx, (uint32_t)w, (uint32_t)h, rgba.data());
	return mGpuId;
}
