/*
** hw_postprocess_motionvectors.h
**
** Camera motion vectors for the AMD FSR 3 upscaler (Vulkan only).
** Header-only on purpose: it needs no new translation unit and no build changes.
**
**---------------------------------------------------------------------------
**
** Copyright 2017-2025 GZDoom Maintainers and Contributors
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
**
*/

#pragma once

#include "v_video.h"
#include "hwrenderer/postprocessing/hw_postprocess.h"

struct MotionVectorUniforms
{
	FVector4 InvViewProj0, InvViewProj1, InvViewProj2, InvViewProj3;
	FVector4 PrevViewProj0, PrevViewProj1, PrevViewProj2, PrevViewProj3;
	FVector2 Scale;
	FVector2 Offset;

	static std::vector<UniformFieldDesc> Desc()
	{
		return
		{
			{ "InvViewProj0", UniformType::Vec4, offsetof(MotionVectorUniforms, InvViewProj0) },
			{ "InvViewProj1", UniformType::Vec4, offsetof(MotionVectorUniforms, InvViewProj1) },
			{ "InvViewProj2", UniformType::Vec4, offsetof(MotionVectorUniforms, InvViewProj2) },
			{ "InvViewProj3", UniformType::Vec4, offsetof(MotionVectorUniforms, InvViewProj3) },
			{ "PrevViewProj0", UniformType::Vec4, offsetof(MotionVectorUniforms, PrevViewProj0) },
			{ "PrevViewProj1", UniformType::Vec4, offsetof(MotionVectorUniforms, PrevViewProj1) },
			{ "PrevViewProj2", UniformType::Vec4, offsetof(MotionVectorUniforms, PrevViewProj2) },
			{ "PrevViewProj3", UniformType::Vec4, offsetof(MotionVectorUniforms, PrevViewProj3) },
			{ "Scale", UniformType::Vec2, offsetof(MotionVectorUniforms, Scale) },
			{ "Offset", UniformType::Vec2, offsetof(MotionVectorUniforms, Offset) }
		};
	}
};

struct FsrViewportUniforms
{
	FVector2 Scale;
	FVector2 Offset;

	static std::vector<UniformFieldDesc> Desc()
	{
		return
		{
			{ "Scale", UniformType::Vec2, offsetof(FsrViewportUniforms, Scale) },
			{ "Offset", UniformType::Vec2, offsetof(FsrViewportUniforms, Offset) }
		};
	}
};

// Reconstructs camera motion from the scene depth buffer and writes prevUV - currUV (RG16F).
// Objects that move on their own are not covered yet (needs a per-draw velocity buffer).
class PPMotionVectors
{
public:
	// invCurrentViewProj: inverse of the jittered current view-projection (VSMatrix::get(), column-major).
	// prevViewProj: jittered previous view-projection (VSMatrix::get(), column-major).
	void Render(PPRenderState *renderstate, int sceneWidth, int sceneHeight, const float *invCurrentViewProj, const float *prevViewProj)
	{
		if (sceneWidth <= 0 || sceneHeight <= 0 || !invCurrentViewProj || !prevViewProj)
			return;

		UpdateTextures(sceneWidth, sceneHeight);

		MotionVectorUniforms uniforms;
		uniforms.InvViewProj0 = { invCurrentViewProj[0], invCurrentViewProj[1], invCurrentViewProj[2], invCurrentViewProj[3] };
		uniforms.InvViewProj1 = { invCurrentViewProj[4], invCurrentViewProj[5], invCurrentViewProj[6], invCurrentViewProj[7] };
		uniforms.InvViewProj2 = { invCurrentViewProj[8], invCurrentViewProj[9], invCurrentViewProj[10], invCurrentViewProj[11] };
		uniforms.InvViewProj3 = { invCurrentViewProj[12], invCurrentViewProj[13], invCurrentViewProj[14], invCurrentViewProj[15] };
		uniforms.PrevViewProj0 = { prevViewProj[0], prevViewProj[1], prevViewProj[2], prevViewProj[3] };
		uniforms.PrevViewProj1 = { prevViewProj[4], prevViewProj[5], prevViewProj[6], prevViewProj[7] };
		uniforms.PrevViewProj2 = { prevViewProj[8], prevViewProj[9], prevViewProj[10], prevViewProj[11] };
		uniforms.PrevViewProj3 = { prevViewProj[12], prevViewProj[13], prevViewProj[14], prevViewProj[15] };
		uniforms.Scale = screen->SceneScale();
		uniforms.Offset = screen->SceneOffset();

		renderstate->PushGroup("motionvectors");

		renderstate->Clear();
		renderstate->Shader = &Shader;
		renderstate->Uniforms.Set(uniforms);
		renderstate->Viewport.left = 0;
		renderstate->Viewport.top = 0;
		renderstate->Viewport.width = sceneWidth;
		renderstate->Viewport.height = sceneHeight;
		renderstate->SetInputSceneDepth(0, PPFilterMode::Nearest);
		renderstate->SetOutputTexture(&Texture);
		renderstate->SetShaderReadOutput();
		renderstate->SetNoBlend();
		renderstate->Draw();

		renderstate->PopGroup();
	}

	// RG16F at scene resolution, valid after Render().
	PPTexture Texture;

private:
	void UpdateTextures(int width, int height)
	{
		if (width == LastWidth && height == LastHeight)
			return;

		Texture = { width, height, PixelFormat::Rg16f };

		LastWidth = width;
		LastHeight = height;
	}

	int LastWidth = 0;
	int LastHeight = 0;

	PPShader Shader = { "shaders/pp/motionvectors.fp", "", MotionVectorUniforms::Desc() };
};

// Converts the engine's depth-stencil attachment into the 32-bit sampled depth
// texture format required by FidelityFX.
class PPFsrDepthCopy
{
public:
	void Render(PPRenderState *renderstate, int width, int height)
	{
		if (width <= 0 || height <= 0)
			return;
		if (width != LastWidth || height != LastHeight)
		{
			Texture = { width, height, PixelFormat::R32f };
			LastWidth = width;
			LastHeight = height;
		}
		renderstate->Clear();
		renderstate->Shader = &Shader;
		FsrViewportUniforms uniforms;
		uniforms.Scale = screen->SceneScale();
		uniforms.Offset = screen->SceneOffset();
		renderstate->Uniforms.Set(uniforms);
		renderstate->Viewport = { 0, 0, width, height };
		renderstate->SetInputSceneDepth(0, PPFilterMode::Nearest);
		renderstate->SetOutputTexture(&Texture);
		renderstate->SetShaderReadOutput();
		renderstate->SetNoBlend();
		renderstate->Draw();
	}

	PPTexture Texture;
	PPShader Shader = { "shaders/pp/fsrdepth.fp", "", FsrViewportUniforms::Desc() };

private:
	int LastWidth = 0;
	int LastHeight = 0;
};

class PPFsrColorCopy
{
public:
	void Render(PPRenderState *renderstate, int width, int height)
	{
		if (width <= 0 || height <= 0)
			return;
		if (width != LastWidth || height != LastHeight)
		{
			Texture = { width, height, PixelFormat::Rgba16f };
			LastWidth = width;
			LastHeight = height;
		}
		renderstate->Clear();
		renderstate->Shader = &Shader;
		FsrViewportUniforms uniforms;
		uniforms.Scale = screen->SceneScale();
		uniforms.Offset = screen->SceneOffset();
		renderstate->Uniforms.Set(uniforms);
		renderstate->Viewport = { 0, 0, width, height };
		renderstate->SetInputSceneColor(0, PPFilterMode::Nearest);
		renderstate->SetOutputTexture(&Texture);
		renderstate->SetShaderReadOutput();
		renderstate->SetNoBlend();
		renderstate->Draw();
	}

	PPTexture Texture;
	PPShader Shader = { "shaders/pp/fsrcolor.fp", "", FsrViewportUniforms::Desc() };

private:
	int LastWidth = 0;
	int LastHeight = 0;
};

// Single instance used by the Vulkan renderer.
inline PPMotionVectors hw_motionvectors;
inline PPFsrDepthCopy hw_fsr_depth_copy;
inline PPFsrColorCopy hw_fsr_color_copy;
