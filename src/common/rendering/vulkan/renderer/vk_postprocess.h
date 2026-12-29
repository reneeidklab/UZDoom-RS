/*
** vk_postprocess.h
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

#pragma once

#include <functional>
#include <map>
#include <array>

#include "hwrenderer/postprocessing/hw_postprocess.h"
#include "zvulkan/vulkanobjects.h"
#include "zvulkan/vulkanbuilders.h"
#include "vulkan/textures/vk_imagetransition.h"

class FString;

class VkPPShader;
class VkPPTexture;
class PipelineBarrier;
class VulkanRenderDevice;

// AMD FSR 3 frame setup (called from BeginFrame) and shutdown (called before the device is destroyed).
void VkFSRBeginFrame(VulkanRenderDevice* fb);
void VkFSRShutdown();
// Turns FSR off for the rest of the session after an error, so the renderer keeps running without it.
void VkFSRDisable(const char* reason);
// Writes to fsr_trace.log that an exception was caught in FSR code; the last "stage:" line says where.
void VkFSRReportException(const char* where);

class VkTextureImage;

class VkPostprocess
{
public:
	VkPostprocess(VulkanRenderDevice* fb);
	~VkPostprocess();

	void SetActiveRenderTarget();
	void PostProcessScene(int fixedcm, float flash, const std::function<void()> &afterBloomDrawEndScene2D);

	// AMD FSR 3: motion vectors, upscale of the scene into PipelineImage. False = caller uses the normal blit.
	bool UpscaleSceneFSR();

	void AmbientOccludeScene(float m5);
	void BlurScene(float gameinfobluramount);
	void ClearTonemapPalette();

	void UpdateShadowMap();

	void ImageTransitionScene(bool undefinedSrcLayout);

	void BlitSceneToPostprocess();
	void BlitCurrentToImage(VkTextureImage *image, VkImageLayout finallayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
	void CopyCurrentToImage(VkTextureImage *image, VkImageLayout finallayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
	void DrawPresentTexture(const IntRect &box, bool applyGamma, bool screenshot);

	int GetCurrentPipelineImage() const { return mCurrentPipelineImage; }

	VulkanBuffer* GetAutomaticUniformsBuffer() { return AutomaticUniformsBuffer.get(); }

private:
	void NextEye(int eyeCount);

	VulkanRenderDevice* fb = nullptr;

	int mCurrentPipelineImage = 0;

	std::unique_ptr<VulkanBuffer> AutomaticUniformsBuffer;

	// AMD FSR 3 state
	std::unique_ptr<VkTextureImage> FSROutput;
	std::unique_ptr<VulkanImageView> FSRInitView;
	std::unique_ptr<VulkanRenderPass> FSRInitPass;
	std::unique_ptr<VulkanFramebuffer> FSRInitFramebuffer;
	float mPrevViewProj[16] = {};
	bool mHavePrevViewProj = false;
	int mFSRRenderWidth = 0;
	int mFSRRenderHeight = 0;

	friend class VkPPRenderState;
};
