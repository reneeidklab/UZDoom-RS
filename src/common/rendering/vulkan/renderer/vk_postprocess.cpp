/*
** vk_postprocess.cpp
**
** Vulkan backend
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
** Copyright 2016-2020 Magnus Norddahl
**
** SPDX-License-Identifier: Zlib
**
**---------------------------------------------------------------------------
**
*/

#include "vk_postprocess.h"
#include "vulkan/shaders/vk_shader.h"
#include <zvulkan/vulkanswapchain.h>
#include <zvulkan/vulkanbuilders.h>
#include "vulkan/system/vk_renderdevice.h"
#include "vulkan/system/vk_hwbuffer.h"
#include "vulkan/system/vk_commandbuffer.h"
#include "vulkan/renderer/vk_renderstate.h"
#include "vulkan/renderer/vk_pprenderstate.h"
#include "vulkan/shaders/vk_ppshader.h"
#include "vulkan/textures/vk_pptexture.h"
#include "vulkan/textures/vk_renderbuffers.h"
#include "vulkan/textures/vk_imagetransition.h"
#include "vulkan/textures/vk_texture.h"
#include "vulkan/textures/vk_framebuffer.h"
#include "hw_cvars.h"
#include "hwrenderer/postprocessing/hw_postprocess.h"
#include "hwrenderer/postprocessing/hw_postprocess_cvars.h"
#include "hw_vrmodes.h"
#include "flatvertices.h"
#include "r_videoscale.h"
#include "printf.h"
#include "hwrenderer/postprocessing/hw_fsr.h"
#include "hwrenderer/postprocessing/hw_postprocess_motionvectors.h"
#include "vulkan/renderer/vk_fsr.h"
#include <string>

#include "i_time.h"
#include "g_levellocals.h"

EXTERN_CVAR(Int, gl_dither_bpc)
extern bool fsr_external_mods_loaded;

VkPostprocess::VkPostprocess(VulkanRenderDevice* fb) : fb(fb)
{
	// Create buffer for automatic uniforms (12 bytes: 3 floats)
	AutomaticUniformsBuffer = BufferBuilder()
	.Size(16)  // 16 bytes (pad to alignment)
	.Usage(VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT, VMA_MEMORY_USAGE_CPU_TO_GPU)
	.DebugName("AutomaticUniformsBuffer")
	.Create(fb->device.get());
}

VkPostprocess::~VkPostprocess()
{
}

void VkPostprocess::SetActiveRenderTarget()
{
	auto buffers = fb->GetBuffers();

	VkImageTransition()
		.AddImage(&buffers->PipelineImage[mCurrentPipelineImage], VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, false)
		.AddImage(&buffers->PipelineDepthStencil, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL, false)
		.Execute(fb->GetCommands()->GetDrawCommands());

	fb->GetRenderState()->SetRenderTarget(&buffers->PipelineImage[mCurrentPipelineImage], buffers->PipelineDepthStencil.View.get(), buffers->GetWidth(), buffers->GetHeight(), VK_FORMAT_R16G16B16A16_SFLOAT, VK_SAMPLE_COUNT_1_BIT);
}

void VkPostprocess::PostProcessScene(int fixedcm, float flash, const std::function<void()> &afterBloomDrawEndScene2D)
{
	int sceneWidth = fb->GetBuffers()->GetSceneWidth();
	int sceneHeight = fb->GetBuffers()->GetSceneHeight();

	VkPPRenderState renderstate(fb);

	renderstate.TimeDelta = static_cast<float>(GetDeltaTime());
	renderstate.Time = static_cast<float>(fb->FrameTime / 1000.0);
	renderstate.TimeGame = static_cast<float>(primaryLevel->LocalWorldTimer / (double)GameTicRate);

	// Upload automatic uniforms to buffer
	struct AutomaticUniforms {
		float InputTimeDelta;
		float InputTime;
		float InputTimeGame;
		float padding;  // Align to 16 bytes
	} autoUniforms;

	autoUniforms.InputTimeDelta = renderstate.TimeDelta;
	autoUniforms.InputTime = renderstate.Time;
	autoUniforms.InputTimeGame = renderstate.TimeGame;
	autoUniforms.padding = 0.0f;

	void* data = AutomaticUniformsBuffer->Map(0, sizeof(autoUniforms));
	memcpy(data, &autoUniforms, sizeof(autoUniforms));
	AutomaticUniformsBuffer->Unmap();

	hw_postprocess.Pass1(&renderstate, fixedcm, sceneWidth, sceneHeight);
	SetActiveRenderTarget();
	afterBloomDrawEndScene2D();
	hw_postprocess.Pass2(&renderstate, fixedcm, flash, sceneWidth, sceneHeight);
}

void VkPostprocess::BlitSceneToPostprocess()
{
	fb->GetRenderState()->EndRenderPass();

	auto buffers = fb->GetBuffers();
	auto cmdbuffer = fb->GetCommands()->GetDrawCommands();

	mCurrentPipelineImage = 0;

	VkImageTransition()
		.AddImage(&buffers->SceneColor, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, false)
		.AddImage(&buffers->PipelineImage[mCurrentPipelineImage], VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, true)
		.Execute(fb->GetCommands()->GetDrawCommands());

	if (buffers->GetSceneSamples() != VK_SAMPLE_COUNT_1_BIT)
	{
		auto sceneColor = buffers->SceneColor.Image.get();
		VkImageResolve resolve = {};
		resolve.srcOffset = { 0, 0, 0 };
		resolve.srcSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
		resolve.srcSubresource.mipLevel = 0;
		resolve.srcSubresource.baseArrayLayer = 0;
		resolve.srcSubresource.layerCount = 1;
		resolve.dstOffset = { 0, 0, 0 };
		resolve.dstSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
		resolve.dstSubresource.mipLevel = 0;
		resolve.dstSubresource.baseArrayLayer = 0;
		resolve.dstSubresource.layerCount = 1;
		resolve.extent = { (uint32_t)sceneColor->width, (uint32_t)sceneColor->height, 1 };
		cmdbuffer->resolveImage(
			sceneColor->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
			buffers->PipelineImage[mCurrentPipelineImage].Image->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
			1, &resolve);
	}
	else
	{
		auto sceneColor = buffers->SceneColor.Image.get();
		VkImageBlit blit = {};
		blit.srcOffsets[0] = { 0, 0, 0 };
		blit.srcOffsets[1] = { sceneColor->width, sceneColor->height, 1 };
		blit.srcSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
		blit.srcSubresource.mipLevel = 0;
		blit.srcSubresource.baseArrayLayer = 0;
		blit.srcSubresource.layerCount = 1;
		blit.dstOffsets[0] = { 0, 0, 0 };
		blit.dstOffsets[1] = { sceneColor->width, sceneColor->height, 1 };
		blit.dstSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
		blit.dstSubresource.mipLevel = 0;
		blit.dstSubresource.baseArrayLayer = 0;
		blit.dstSubresource.layerCount = 1;
		cmdbuffer->blitImage(
			sceneColor->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
			buffers->PipelineImage[mCurrentPipelineImage].Image->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
			1, &blit, VK_FILTER_NEAREST);
	}
}

void VkPostprocess::ImageTransitionScene(bool undefinedSrcLayout)
{
	auto buffers = fb->GetBuffers();

	VkImageTransition()
		.AddImage(&buffers->SceneColor, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, undefinedSrcLayout)
		.AddImage(&buffers->SceneFog, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, undefinedSrcLayout)
		.AddImage(&buffers->SceneNormal, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, undefinedSrcLayout)
		.AddImage(&buffers->SceneDepthStencil, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL, undefinedSrcLayout)
		.Execute(fb->GetCommands()->GetDrawCommands());
}

void VkPostprocess::BlitCurrentToImage(VkTextureImage *dstimage, VkImageLayout finallayout)
{
	fb->GetRenderState()->EndRenderPass();

	auto srcimage = &fb->GetBuffers()->PipelineImage[mCurrentPipelineImage];
	auto cmdbuffer = fb->GetCommands()->GetDrawCommands();

	VkImageTransition()
		.AddImage(srcimage, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, false)
		.AddImage(dstimage, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, true)
		.Execute(cmdbuffer);

	VkImageBlit blit = {};
	blit.srcOffsets[0] = { 0, 0, 0 };
	blit.srcOffsets[1] = { srcimage->Image->width, srcimage->Image->height, 1 };
	blit.srcSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
	blit.srcSubresource.mipLevel = 0;
	blit.srcSubresource.baseArrayLayer = 0;
	blit.srcSubresource.layerCount = 1;
	blit.dstOffsets[0] = { 0, 0, 0 };
	blit.dstOffsets[1] = { dstimage->Image->width, dstimage->Image->height, 1 };
	blit.dstSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
	blit.dstSubresource.mipLevel = 0;
	blit.dstSubresource.baseArrayLayer = 0;
	blit.dstSubresource.layerCount = 1;

	cmdbuffer->blitImage(
		srcimage->Image->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
		dstimage->Image->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
		1, &blit, VK_FILTER_NEAREST);

	VkImageTransition()
		.AddImage(dstimage, finallayout, false)
		.Execute(cmdbuffer);
}

void VkPostprocess::CopyCurrentToImage(VkTextureImage *dstimage, VkImageLayout finallayout)
{
	fb->GetRenderState()->EndRenderPass();

	auto srcimage = &fb->GetBuffers()->PipelineImage[mCurrentPipelineImage];
	auto cmdbuffer = fb->GetCommands()->GetDrawCommands();
	if (srcimage->Image->width != dstimage->Image->width || srcimage->Image->height != dstimage->Image->height) return;

	VkImageTransition()
	.AddImage(srcimage, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, false)
	.AddImage(dstimage, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, true)
	.Execute(cmdbuffer);

	VkImageCopy region = {};
	region.srcSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
	region.srcSubresource.layerCount = 1;
	region.dstSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
	region.dstSubresource.layerCount = 1;
	region.extent.width = srcimage->Image->width;
	region.extent.height = srcimage->Image->height;
	region.extent.depth = 1;

	cmdbuffer->copyImage(
		srcimage->Image->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
		dstimage->Image->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
		1, &region
	);

	VkImageTransition()
	.AddImage(srcimage, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, false)
	.AddImage(dstimage, finallayout, false)
	.Execute(cmdbuffer);
}

void VkPostprocess::DrawPresentTexture(const IntRect &box, bool applyGamma, bool screenshot)
{
	VkPPRenderState renderstate(fb);

	if (!screenshot) // Already applied as we are actually copying the last frame here (GetScreenshotBuffer is called after swap)
		hw_postprocess.customShaders.Run(&renderstate, "screen");

	PresentUniforms uniforms;
	if (!applyGamma)
	{
		uniforms.InvGamma = 1.0f;
		uniforms.Contrast = 1.0f;
		uniforms.Saturation = 1.0f;
		uniforms.BlackPoint = 0.0f;
		uniforms.WhitePoint = 1.0f;
	}
	else
	{
		uniforms.InvGamma = 1.0f / clamp<float>(vid_gamma, 0.1f, 4.f);
		uniforms.Contrast = clamp<float>(vid_contrast, 0.1f, 3.f);
		uniforms.Saturation = clamp<float>(vid_saturation, -15.0f, 15.f);
		uniforms.BlackPoint = clamp<float>(vid_i_blackpoint, 0.f, 1.f);
		uniforms.WhitePoint = clamp<float>(vid_i_whitepoint, 0.f, 5.f);
		uniforms.GrayFormula = static_cast<int>(gl_satformula);
	}

	uniforms.ColorScale = (gl_dither_bpc == -1) ? 255.0f : (float)((1 << gl_dither_bpc) - 1);

	if (screenshot)
	{
		uniforms.Scale = { screen->mScreenViewport.width / (float)fb->GetBuffers()->GetWidth(), screen->mScreenViewport.height / (float)fb->GetBuffers()->GetHeight() };
		uniforms.Offset = { 0.0f, 0.0f };
	}
	else
	{
		uniforms.Scale = { screen->mScreenViewport.width / (float)fb->GetBuffers()->GetWidth(), -screen->mScreenViewport.height / (float)fb->GetBuffers()->GetHeight() };
		uniforms.Offset = { 0.0f, 1.0f };
	}

	if (applyGamma && fb->GetFramebufferManager()->SwapChain->Format().colorSpace == VK_COLOR_SPACE_EXTENDED_SRGB_LINEAR_EXT && !screenshot)
	{
		uniforms.HdrMode = 1;
	}
	else
	{
		uniforms.HdrMode = 0;
	}

	renderstate.Clear();
	renderstate.Shader = &hw_postprocess.present.Present;
	renderstate.Uniforms.Set(uniforms);
	renderstate.Viewport = box;
	renderstate.SetInputCurrent(0, ViewportLinearScale() ? PPFilterMode::Linear : PPFilterMode::Nearest);
	renderstate.SetInputTexture(1, &hw_postprocess.present.Dither, PPFilterMode::Nearest, PPWrapMode::Repeat);
	if (screenshot)
		renderstate.SetOutputNext();
	else
		renderstate.SetOutputSwapChain();
	renderstate.SetNoBlend();
	renderstate.Draw();
}

void VkPostprocess::AmbientOccludeScene(float m5)
{
	int sceneWidth = fb->GetBuffers()->GetSceneWidth();
	int sceneHeight = fb->GetBuffers()->GetSceneHeight();

	VkPPRenderState renderstate(fb);
	hw_postprocess.ssao.Render(&renderstate, m5, sceneWidth, sceneHeight);

	ImageTransitionScene(false);
}

void VkPostprocess::BlurScene(float gameinfobluramount)
{
	int sceneWidth = fb->GetBuffers()->GetSceneWidth();
	int sceneHeight = fb->GetBuffers()->GetSceneHeight();

	VkPPRenderState renderstate(fb);

	auto vrmode = VRMode::GetVRMode(true);
	int eyeCount = vrmode->mEyeCount;
	for (int i = 0; i < eyeCount; ++i)
	{
		hw_postprocess.bloom.RenderBlur(&renderstate, sceneWidth, sceneHeight, gameinfobluramount);
		if (eyeCount - i > 1) NextEye(eyeCount);
	}
}

void VkPostprocess::ClearTonemapPalette()
{
	hw_postprocess.tonemap.ClearTonemapPalette();
}

void VkPostprocess::UpdateShadowMap()
{
	if (screen->mShadowMap.PerformUpdate())
	{
		VkPPRenderState renderstate(fb);
		hw_postprocess.shadowmap.Update(&renderstate);

		VkImageTransition()
			.AddImage(&fb->GetTextureManager()->Shadowmap, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, false)
			.Execute(fb->GetCommands()->GetDrawCommands());

		screen->mShadowMap.FinishUpdate();
	}
}

// ---------------------------------------------------------------------------
// AMD FSR 3
// ---------------------------------------------------------------------------

CVAR(Bool, vk_fsr, false, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)
CUSTOM_CVAR(Int, vk_fsr_preset, 2, CVAR_ARCHIVE | CVAR_GLOBALCONFIG)
{
	// 0 Native, 1 Ultra Quality, 2 Quality, 3 Balanced, 4 Performance
	if (self < 0) self = 0;
	else if (self > 4) self = 4;
}

static bool EnsureFSRRuntime()
{
	if (vkFSR.Loaded())
		return true;

	// The signed loader DLL and the upscaler DLL are copied next to the executable (tools/fsr/copy_fsr_dlls.ps1).
	char exePath[MAX_PATH] = {};
	GetModuleFileNameA(nullptr, exePath, MAX_PATH);
	std::string dir(exePath);
	size_t slash = dir.find_last_of("\\/");
	dir = (slash == std::string::npos) ? std::string() : dir.substr(0, slash + 1);
	return vkFSR.Load((dir + "amd_fidelityfx_loader_vk.dll").c_str());
}

static VkFSRImage MakeFSRImage(VkImage image, VkFormat format, int width, int height, VkImageUsageFlags usage)
{
	VkFSRImage result;
	result.image = image;
	result.info.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO;
	result.info.imageType = VK_IMAGE_TYPE_2D;
	result.info.format = format;
	result.info.extent = { (uint32_t)width, (uint32_t)height, 1 };
	result.info.mipLevels = 1;
	result.info.arrayLayers = 1;
	result.info.samples = VK_SAMPLE_COUNT_1_BIT;
	result.info.tiling = VK_IMAGE_TILING_OPTIMAL;
	result.info.usage = usage;
	return result;
}

// Called at the start of each frame, before the viewport rects are computed.
void VkFSRBeginFrame(VulkanRenderDevice* fb)
{
	static int frameIndex = 0;
	static bool warned = false;
	static bool warnedAboutJitter = false;
	static bool reportedSetup = false;

	hw_fsr.active = false;
	hw_fsr.renderWidth = 0;
	hw_fsr.renderHeight = 0;
	hw_fsr.jitterX = 0.f;
	hw_fsr.jitterY = 0.f;
	hw_fsr.matricesValid = false;

	if (!vk_fsr)
		return;

	const int displayW = fb->GetWidth();
	const int displayH = fb->GetHeight();
	if (displayW <= 0 || displayH <= 0)
	{
		static bool warnedAboutDisplaySize = false;
		if (!warnedAboutDisplaySize)
		{
			Printf("AMD FSR frame setup is waiting for a valid Vulkan display size (currently %dx%d).\n", displayW, displayH);
			warnedAboutDisplaySize = true;
		}
		return;
	}

	const auto &limits = fb->device->PhysicalDevice.Properties.Properties.limits;
	if (!EnsureFSRRuntime())
	{
		if (!warned)
		{
			Printf("AMD FSR unavailable: couldn't load amd_fidelityfx_loader_vk.dll (Windows error %lu). Check that both FidelityFX DLLs are beside the executable and match its architecture.\n", vkFSR.LoadError());
			warned = true;
		}
		return;
	}

	// All presets render at or below display resolution. Keeping the context
	// bound to the current display size avoids the huge allocations caused by
	// using the GPU's maximum image dimension here.
	if (!vkFSR.Create(fb->device.get(), displayW, displayH, displayW, displayH))
	{
		if (!warned)
		{
			Printf("AMD FSR unavailable: FidelityFX context creation failed (error %u) at %dx%d.\n",
				(unsigned)vkFSR.CreateError(), displayW, displayH);
			warned = true;
		}
		return;
	}

	const float scale = hw_FSRPresetScale(vk_fsr_preset);
	const int renderW = max(1, (int)round(displayW / scale));
	const int renderH = max(1, (int)round(displayH / scale));
	if ((uint32_t)renderW > limits.maxImageDimension2D || (uint32_t)renderH > limits.maxImageDimension2D ||
		(uint32_t)renderW > (uint32_t)displayW || (uint32_t)renderH > (uint32_t)displayH)
	{
		if (!warned)
		{
			Printf("AMD FSR unavailable: requested render size %dx%d is outside supported limits.\n", renderW, renderH);
			warned = true;
		}
		return;
	}

	// The FidelityFX Vulkan backend assumes a 32-bit sampled depth image. Some
	// devices (and modded render paths that change buffer requirements) fall back
	// to D24S8, which cannot be safely consumed by FSR. Keep the regular Vulkan
	// path in that case instead of dispatching FSR with an incompatible resource.
	hw_fsr.scale = scale;
	hw_fsr.active = true;
	if (!vkFSR.UpdateJitter(renderW, displayW, frameIndex))
	{
		hw_fsr.active = false;
		if (!warnedAboutJitter)
		{
			Printf("AMD FSR unavailable: FidelityFX failed to calculate jitter for %dx%d -> %dx%d.\n", renderW, renderH, displayW, displayH);
			warnedAboutJitter = true;
		}
		return;
	}
	if (!reportedSetup)
	{
		Printf("AMD FSR context and frame setup succeeded; waiting for a valid scene viewport.\n");
		reportedSetup = true;
	}
	frameIndex++;
}

void VkFSRShutdown()
{
	hw_fsr.active = false;
	vkFSR.Destroy();
}

void VkFSRReportException(const char* where)
{
	VkFSRLog("exception caught in %s; FSR will be turned off", where);
}

void VkFSRDisable(const char* reason)
{
	hw_fsr.active = false;
	hw_fsr.renderWidth = 0;
	hw_fsr.renderHeight = 0;
	vk_fsr = false;
	VkFSRLog("AMD FSR disabled after error: %s", reason);
	Printf("AMD FSR was turned off after an error (%s). The renderer keeps running without it.\n", reason);
}

// Motion vectors -> FSR dispatch -> copy into PipelineImage. Runs after the 3D scene, before post-processing.
bool VkPostprocess::UpscaleSceneFSR()
{
	static bool reportedSkip = false;
	static bool reportedActive = false;
	if (!hw_fsr.active || hw_fsr.renderWidth <= 0 || hw_fsr.renderHeight <= 0 || !hw_fsr.matricesValid || !vkFSR.Ready())
	{
		if (vk_fsr && !reportedSkip)
		{
			if (!hw_fsr.active)
				Printf("AMD FSR is enabled but frame setup is inactive (context ready: %s, display: %dx%d, resource files: %d/%d).\n",
					vkFSR.Ready() ? "yes" : "no", fb->GetWidth(), fb->GetHeight(),
					fileSystem.GetNumWads(), fileSystem.GetMaxIwadNum() + 1);
			else if (hw_fsr.renderWidth <= 0 || hw_fsr.renderHeight <= 0)
				Printf("AMD FSR is enabled but the scene viewport is empty/outside the render target.\n");
			else if (!hw_fsr.matricesValid)
				Printf("AMD FSR is enabled but no valid main-view camera matrices were captured.\n");
			else
				Printf("AMD FSR is enabled but its FidelityFX context is not ready.\n");
			reportedSkip = true;
		}
		return false;
	}

	auto buffers = fb->GetBuffers();
	if (!buffers || !buffers->SceneColor.Image || !buffers->SceneDepthStencil.Image || !buffers->PipelineImage[0].Image)
	{
		if (!reportedSkip)
		{
			Printf("AMD FSR is enabled but Vulkan scene buffers are unavailable.\n");
			reportedSkip = true;
		}
		return false;
	}
	// FSR reads single-sample color and depth; MSAA scenes use the normal path.
	if (buffers->GetSceneSamples() != VK_SAMPLE_COUNT_1_BIT)
	{
		if (!reportedSkip)
		{
			Printf("AMD FSR is enabled but skipped: the scene uses MSAA. Set gl_multisample 0 to test FSR.\n");
			reportedSkip = true;
		}
		return false;
	}

	const int renderW = hw_fsr.renderWidth;
	const int renderH = hw_fsr.renderHeight;
	const int outputLeft = hw_fsr.outputLeft;
	const int outputTop = hw_fsr.outputTop;
	const int displayW = hw_fsr.outputWidth;
	const int displayH = hw_fsr.outputHeight;
	const int renderLeft = screen->mSceneViewport.left;
	const int renderTop = screen->mSceneViewport.top;
	if (displayW <= 0 || displayH <= 0 || outputLeft < 0 || outputTop < 0 ||
		outputLeft + displayW > fb->GetWidth() || outputTop + displayH > fb->GetHeight() ||
		renderLeft < 0 || renderTop < 0 ||
		renderLeft + renderW > buffers->SceneColor.Image->width || renderTop + renderH > buffers->SceneColor.Image->height ||
		renderLeft + renderW > buffers->SceneDepthStencil.Image->width || renderTop + renderH > buffers->SceneDepthStencil.Image->height ||
		buffers->GetSceneSamples() != VK_SAMPLE_COUNT_1_BIT ||
		buffers->PipelineImage[0].Image->width != vkFSR.DisplayWidth() || buffers->PipelineImage[0].Image->height != vkFSR.DisplayHeight())
	{
		if (!reportedSkip)
		{
			Printf("AMD FSR is enabled but scene buffer dimensions do not match (%dx%d render, %dx%d output).\n",
				renderW, renderH, displayW, displayH);
			reportedSkip = true;
		}
		return false;
	}

	VkFSRLog("stage: end render pass");
	fb->GetRenderState()->EndRenderPass();
	auto cmd = fb->GetCommands()->GetDrawCommands();

	VkFSRLog("stage: scene transition");
	// 1. Scene inputs to read-only layouts first: the motion vector pass samples the depth buffer.
	VkImageTransition()
		.AddImage(&buffers->SceneColor, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, false)
		.AddImage(&buffers->SceneDepthStencil, VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL, false)
		.Execute(cmd);

	VkFSRLog("stage: depth copy");
	VkPPRenderState depthState(fb);
	hw_fsr_depth_copy.Render(&depthState, renderW, renderH);
	VkTextureImage* fsrDepth = fb->GetTextureManager()->GetTexture(PPTextureType::PPTexture, &hw_fsr_depth_copy.Texture);
	if (!fsrDepth || !fsrDepth->Image)
		return false;

	VkFSRLog("stage: color copy");
	VkPPRenderState colorState(fb);
	hw_fsr_color_copy.Render(&colorState, renderW, renderH);
	VkTextureImage* fsrColor = fb->GetTextureManager()->GetTexture(PPTextureType::PPTexture, &hw_fsr_color_copy.Texture);
	if (!fsrColor || !fsrColor->Image)
		return false;

	// 2. Motion vectors from the scene depth (scene sub-rect at the internal resolution).
	VkFSRLog("stage: motion vectors");
	VkPPRenderState renderstate(fb);
	const float* prev = mHavePrevViewProj ? mPrevViewProj : hw_fsr.viewProj;
	hw_motionvectors.Render(&renderstate, renderW, renderH, hw_fsr.invViewProj, prev);
	VkTextureImage* motion = fb->GetTextureManager()->GetTexture(PPTextureType::PPTexture, &hw_motionvectors.Texture);
	if (!motion)
		return false;

	// 2. Output image at display resolution (storage-capable). Recreated on size change.
	VkFSRLog("stage: output image");
	if (!FSROutput || !FSROutput->Image || FSROutput->Image->width != displayW || FSROutput->Image->height != displayH)
	{
		VkFSRLog("output image: waiting for queued Vulkan work");
		fb->GetCommands()->WaitForCommands(false);
		VkFSRLog("output image: queue idle");
		FSROutput.reset(new VkTextureImage());
		FSRInitFramebuffer.reset();
		FSRInitPass.reset();
		FSRInitView.reset();
		ImageBuilder outputBuilder;
		outputBuilder
			.Size(displayW, displayH)
			.Format(VK_FORMAT_R16G16B16A16_SFLOAT)
			.Usage(VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)
			.DebugName("FSROutput");
		if (!outputBuilder.IsFormatSupported(fb->device.get(), 0))
		{
			VkFSRLog("output image: RGBA16F storage/sampled/transfer usage unsupported at %dx%d", displayW, displayH);
			return false;
		}
		VkFSRLog("output image: creating RGBA16F %dx%d", displayW, displayH);
		FSROutput->Image = outputBuilder.Create(fb->device.get());
		VkFSRLog("output image: created successfully");
		FSRInitView = ImageViewBuilder().Image(FSROutput->Image.get(), VK_FORMAT_R16G16B16A16_SFLOAT).Create(fb->device.get());
		RenderPassBuilder initPassBuilder;
		initPassBuilder.AddAttachment(VK_FORMAT_R16G16B16A16_SFLOAT, VK_SAMPLE_COUNT_1_BIT,
			VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_STORE,
			VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_GENERAL);
		initPassBuilder.AddExternalSubpassDependency(VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
			VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT, VK_ACCESS_SHADER_WRITE_BIT);
		initPassBuilder.AddSubpass().AddSubpassColorAttachmentRef(0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
		FSRInitPass = initPassBuilder.Create(fb->device.get());
		FSRInitFramebuffer = FramebufferBuilder().RenderPass(FSRInitPass.get()).AddAttachment(FSRInitView.get())
			.Size(displayW, displayH).Create(fb->device.get());
		RenderPassBegin().RenderPass(FSRInitPass.get()).RenderArea(0, 0, displayW, displayH)
			.Framebuffer(FSRInitFramebuffer.get()).AddClearColor(0.f, 0.f, 0.f, 0.f).Execute(fb->GetCommands()->GetDrawCommands());
		FSROutput->Layout = VK_IMAGE_LAYOUT_GENERAL;
		VkFSRLog("output image initialized to GENERAL via render pass");
	}

	// 4. Explicitly transition all FSR resources and state that no queue-family transfer is involved.
	VkFSRLog("stage: output compute barrier");
	VkImageMemoryBarrier barrier = {};
	auto initBarrier = [](VkImageMemoryBarrier& barrier, VkImage image, VkImageLayout oldLayout, VkImageLayout newLayout,
		VkAccessFlags srcAccess, VkAccessFlags dstAccess)
	{
		barrier.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER;
		barrier.srcAccessMask = srcAccess;
		barrier.dstAccessMask = dstAccess;
		barrier.oldLayout = oldLayout;
		barrier.newLayout = newLayout;
		barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
		barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
		barrier.image = image;
		barrier.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
		barrier.subresourceRange.baseMipLevel = 0;
		barrier.subresourceRange.levelCount = 1;
		barrier.subresourceRange.baseArrayLayer = 0;
		barrier.subresourceRange.layerCount = 1;
	};
	VkImageLayout outputOldLayout = FSROutput->Layout;
	VkAccessFlags outputSrcAccess = 0;
	VkPipelineStageFlags outputSrcStage = VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT;
	if (outputOldLayout == VK_IMAGE_LAYOUT_GENERAL)
	{
		outputSrcAccess = VK_ACCESS_SHADER_WRITE_BIT;
		outputSrcStage = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
	}
	else if (outputOldLayout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL)
	{
		outputSrcAccess = VK_ACCESS_TRANSFER_READ_BIT;
		outputSrcStage = VK_PIPELINE_STAGE_TRANSFER_BIT;
	}
	else if (outputOldLayout != VK_IMAGE_LAYOUT_UNDEFINED)
	{
		VkFSRLog("FSR rejected unsupported output layout %d", (int)outputOldLayout);
		return false;
	}
	VkFSRLog("input textures are shader-read via render-pass final layout");
	if (outputOldLayout != VK_IMAGE_LAYOUT_GENERAL)
	{
		initBarrier(barrier, FSROutput->Image->image, outputOldLayout, VK_IMAGE_LAYOUT_GENERAL,
			outputSrcAccess, VK_ACCESS_SHADER_WRITE_BIT);
		VkFSRLog("output barrier begin (old layout %d)", (int)outputOldLayout);
		vkCmdPipelineBarrier(cmd->buffer, outputSrcStage, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
			0, 0, nullptr, 0, nullptr, 1, &barrier);
		VkFSRLog("output compute barrier recorded");
	}
	FSROutput->Layout = VK_IMAGE_LAYOUT_GENERAL;

	// 4. Dispatch.
	const VkFSRImage color = MakeFSRImage(fsrColor->Image->image, VK_FORMAT_R16G16B16A16_SFLOAT,
		renderW, renderH, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT);
	const VkFSRImage depth = MakeFSRImage(fsrDepth->Image->image, VK_FORMAT_R32_SFLOAT,
		renderW, renderH, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT);
	const VkFSRImage motionImage = MakeFSRImage(motion->Image->image, VK_FORMAT_R16G16_SFLOAT,
		motion->Image->width, motion->Image->height, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT);
	const VkFSRImage output = MakeFSRImage(FSROutput->Image->image, VK_FORMAT_R16G16B16A16_SFLOAT,
		displayW, displayH, VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT);

	VkFSRLog("stage: dispatch call");
	VkFSRLog("dispatch render=%dx%d output=%dx%d reset=%d", renderW, renderH, displayW, displayH, mHavePrevViewProj ? 0 : 1);
	const bool reset = !mHavePrevViewProj || mFSRRenderWidth != renderW || mFSRRenderHeight != renderH;
	const float frameMs = static_cast<float>(GetDeltaTime()) * 1000.0f;
	const bool ok = vkFSR.Dispatch(cmd->buffer, color, depth, motionImage, output, renderW, renderH, displayW, displayH, frameMs, reset,
		screen->GetZNear(), screen->GetZFar(), hw_fsr.fovY);
	VkFSRLog("stage: output transition complete");
	if (!ok)
	{
		// Turn FSR off instead of leaving it armed for the next frame; the log says which call failed.
		VkFSRDisable("FidelityFX dispatch returned an error, see fsr_trace.log");
		return false;
	}

	// Preserve the rest of the scene image and replace only the upscaled viewport.
	BlitSceneToPostprocess();
	mCurrentPipelineImage = 0;
	VkImageTransition()
		.AddImage(FSROutput.get(), VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, false)
		.AddImage(&buffers->PipelineImage[mCurrentPipelineImage], VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, false)
		.Execute(cmd);

	VkImageCopy region = {};
	region.srcSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
	region.srcSubresource.layerCount = 1;
	region.dstSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
	region.dstSubresource.layerCount = 1;
	region.extent.width = displayW;
	region.extent.height = displayH;
	region.extent.depth = 1;
	region.dstOffset = { outputLeft, outputTop, 0 };
	cmd->copyImage(FSROutput->Image->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
		buffers->PipelineImage[mCurrentPipelineImage].Image->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);

	// Restore the display-resolution scene rectangle for post-processing.
	buffers->SetSceneSize(displayW, displayH);
	fb->mSceneViewport.left = outputLeft;
	fb->mSceneViewport.top = outputTop;
	fb->mSceneViewport.width = displayW;
	fb->mSceneViewport.height = displayH;

	// 7. Remember this frame's camera for the next frame's motion vectors.
	memcpy(mPrevViewProj, hw_fsr.viewProj, sizeof(mPrevViewProj));
	mHavePrevViewProj = true;
	mFSRRenderWidth = renderW;
	mFSRRenderHeight = renderH;
	if (!reportedActive)
	{
		Printf("AMD FSR 3 is processing frames (%dx%d -> %dx%d).\n", renderW, renderH, displayW, displayH);
		reportedActive = true;
		reportedSkip = false;
	}
	return true;
}

void VkPostprocess::NextEye(int eyeCount)
{
}
