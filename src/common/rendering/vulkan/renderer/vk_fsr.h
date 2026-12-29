/*
** vk_fsr.h
**
** AMD FSR 3 upscaler for the Vulkan backend (header-only).
** Calls the signed FidelityFX loader DLL through the ffx_api function pointers.
**
** Include paths needed by the build (FidelityFX SDK, signed DLLs next to the executable):
**   libraries/FidelityFX-SDK/Kits/FidelityFX/api/include
**   libraries/FidelityFX-SDK/Kits/FidelityFX/upscalers/include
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

#define NOMINMAX
#include <windows.h>
#include <zvulkan/vulkandevice.h>
#include <zvulkan/vulkanobjects.h>

#include "../../../../../libraries/FidelityFX-SDK/Kits/FidelityFX/api/include/ffx_api.h"
#include "../../../../../libraries/FidelityFX-SDK/Kits/FidelityFX/api/include/vk/ffx_api_vk.h"
#include "../../../../../libraries/FidelityFX-SDK/Kits/FidelityFX/upscalers/include/ffx_upscale.h"

#include "hwrenderer/postprocessing/hw_fsr.h"

#include <cstdarg>
#include <cstdio>
#include <string>

// Appends one line to fsr_trace.log next to the executable. The file is opened and closed on every
// call, so each line reaches the disk even if the process dies right after. The game's own console
// output is lost on a hard crash, which is why this exists.
inline void VkFSRLog(const char* fmt, ...)
{
	char exePath[MAX_PATH] = {};
	GetModuleFileNameA(nullptr, exePath, MAX_PATH);
	std::string path(exePath);
	size_t slash = path.find_last_of("\\/");
	path = (slash == std::string::npos ? std::string() : path.substr(0, slash + 1)) + "fsr_trace.log";

	FILE* f = fopen(path.c_str(), "a");
	if (!f)
		return;
	SYSTEMTIME st;
	GetLocalTime(&st);
	fprintf(f, "[%02u:%02u:%02u.%03u] ", (unsigned)st.wHour, (unsigned)st.wMinute, (unsigned)st.wSecond, (unsigned)st.wMilliseconds);
	va_list args;
	va_start(args, fmt);
	vfprintf(f, fmt, args);
	va_end(args);
	fprintf(f, "\n");
	fclose(f);
}

// Receives error and warning text from the FidelityFX runtime (registered with ffxConfigure).
inline void VkFSRDllMessage(uint32_t type, const wchar_t* message)
{
	VkFSRLog("  FidelityFX %s: %ls", type == FFX_API_MESSAGE_TYPE_ERROR ? "error" : "warning", message ? message : L"(null)");
}

// Images used by one upscale dispatch. Each needs its VkImageCreateInfo for the FSR resource description.
struct VkFSRImage
{
	VkImage image = VK_NULL_HANDLE;
	VkImageCreateInfo info = {};
};

// Function table filled from the loader DLL (same members as ffx_api_loader.h, without its platform checks).
struct FsrFunctions
{
	PfnFfxCreateContext CreateContext = nullptr;
	PfnFfxDestroyContext DestroyContext = nullptr;
	PfnFfxQuery Query = nullptr;
	PfnFfxDispatch Dispatch = nullptr;
	PfnFfxConfigure Configure = nullptr;
};

class VkFSR
{
public:
	// No teardown here: the context must be destroyed by VkFSRShutdown() while the VkDevice is alive.
	~VkFSR() = default;

	// Loads the loader DLL (amd_fidelityfx_loader_vk.dll) from the given path. The upscaler DLL
	// (amd_fidelityfx_upscaler_vk.dll) must sit next to it.
	bool Load(const char* loaderPath)
	{
		if (mModule)
			return true;

		mModule = LoadLibraryA(loaderPath);
		if (!mModule)
		{
			mLoadError = GetLastError();
			return false;
		}

		mFns.CreateContext = (PfnFfxCreateContext)GetProcAddress(mModule, "ffxCreateContext");
		mFns.DestroyContext = (PfnFfxDestroyContext)GetProcAddress(mModule, "ffxDestroyContext");
		mFns.Query = (PfnFfxQuery)GetProcAddress(mModule, "ffxQuery");
		mFns.Dispatch = (PfnFfxDispatch)GetProcAddress(mModule, "ffxDispatch");
		mFns.Configure = (PfnFfxConfigure)GetProcAddress(mModule, "ffxConfigure");
		if (!mFns.CreateContext || !mFns.DestroyContext || !mFns.Query || !mFns.Dispatch)
		{
			mLoadError = ERROR_PROC_NOT_FOUND;
			FreeLibrary(mModule);
			mModule = nullptr;
			return false;
		}
		VkFSRLog("Loaded FidelityFX loader DLL (ffxConfigure %s).", mFns.Configure ? "present" : "missing");

		// Do not install the FidelityFX global debug callback here. Some Vulkan
		// drivers (notably AMDVLK) can fault inside ffxConfigure during startup.
		// The explicit FSR trace below remains available for our own call stages.
		return true;
	}

	bool Loaded() const { return mModule != nullptr; }
	bool Ready() const { return mContext != nullptr; }
	DWORD LoadError() const { return mLoadError; }
	ffxReturnCode_t CreateError() const { return mCreateError; }
	int DisplayWidth() const { return mDisplayWidth; }
	int DisplayHeight() const { return mDisplayHeight; }

	// Creates the upscaler context for the given output size. Recreated when the size changes.
	bool Create(VulkanDevice* device, int displayWidth, int displayHeight, int maxRenderWidth, int maxRenderHeight)
	{
		if (!mModule || !device || displayWidth <= 0 || displayHeight <= 0 || maxRenderWidth < displayWidth || maxRenderHeight < displayHeight)
			return false;
		if (mContext && mDisplayWidth == displayWidth && mDisplayHeight == displayHeight &&
			mMaxRenderWidth == maxRenderWidth && mMaxRenderHeight == maxRenderHeight)
			return true;

		Destroy();

		ffxCreateBackendVKDesc backend = {};
		backend.header.type = FFX_API_CREATE_CONTEXT_DESC_TYPE_BACKEND_VK;
		backend.deviceContext.vkDevice = device->device;
		backend.deviceContext.vkPhysicalDevice = device->PhysicalDevice.Device;
		backend.deviceContext.vkDeviceProcAddr = vkGetDeviceProcAddr;

		ffxCreateContextDescUpscale upscale = {};
		upscale.header.type = FFX_API_CREATE_CONTEXT_DESC_TYPE_UPSCALE;
		upscale.header.pNext = &backend.header;
		// Linear HDR input; depth is standard (not inverted, finite far plane);
		// motion vectors include the jitter and FSR removes it.
		upscale.flags = FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE | FFX_UPSCALE_ENABLE_MOTION_VECTORS_JITTER_CANCELLATION;
		upscale.maxRenderSize = { (uint32_t)maxRenderWidth, (uint32_t)maxRenderHeight };
		upscale.maxUpscaleSize = { (uint32_t)displayWidth, (uint32_t)displayHeight };
		upscale.fpMessage = nullptr;

		VkFSRLog("ffxCreateContext upscale %dx%d (max render %dx%d)", displayWidth, displayHeight, maxRenderWidth, maxRenderHeight);
		ffxReturnCode_t rc = mFns.CreateContext(&mContext, &upscale.header, nullptr);
		mCreateError = rc;
		VkFSRLog("ffxCreateContext returned %u", (unsigned)rc);
		if (rc != FFX_API_RETURN_OK || !mContext)
		{
			mContext = nullptr;
			return false;
		}

		mDisplayWidth = displayWidth;
		mDisplayHeight = displayHeight;
		mMaxRenderWidth = maxRenderWidth;
		mMaxRenderHeight = maxRenderHeight;
		return true;
	}

	void Destroy()
	{
		if (mContext && mFns.DestroyContext)
			mFns.DestroyContext(&mContext, nullptr);
		mContext = nullptr;
		mDisplayWidth = mDisplayHeight = 0;
		mMaxRenderWidth = mMaxRenderHeight = 0;
	}

	// Fills hw_fsr with this frame's subpixel jitter (in render pixels). Call once per frame, before projection.
	bool UpdateJitter(int renderWidth, int displayWidth, int frameIndex)
	{
		if (!mContext || renderWidth <= 0 || displayWidth <= 0)
			return false;

		int32_t phaseCount = 0;
		ffxQueryDescUpscaleGetJitterPhaseCount phaseDesc = {};
		phaseDesc.header.type = FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTERPHASECOUNT;
		phaseDesc.renderWidth = renderWidth;
		phaseDesc.displayWidth = displayWidth;
		phaseDesc.pOutPhaseCount = &phaseCount;
		if (mFns.Query(&mContext, &phaseDesc.header) != FFX_API_RETURN_OK || phaseCount <= 0)
			return false;

		float jx = 0.f, jy = 0.f;
		ffxQueryDescUpscaleGetJitterOffset offsetDesc = {};
		offsetDesc.header.type = FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTEROFFSET;
		offsetDesc.index = frameIndex % phaseCount;
		offsetDesc.phaseCount = phaseCount;
		offsetDesc.pOutX = &jx;
		offsetDesc.pOutY = &jy;
		if (mFns.Query(&mContext, &offsetDesc.header) != FFX_API_RETURN_OK)
			return false;

		hw_fsr.jitterX = jx;
		hw_fsr.jitterY = jy;
		return true;
	}

	// Records the upscale into `cmd`. Inputs must already be in their shader-read layouts and the
	// output in GENERAL layout (the caller transitions them). Returns false if the dispatch failed.
	bool Dispatch(VkCommandBuffer cmd, const VkFSRImage& color, const VkFSRImage& depth, const VkFSRImage& motion, const VkFSRImage& output,
		int renderWidth, int renderHeight, int upscaleWidth, int upscaleHeight,
		float frameTimeMs, bool reset, float zNear, float zFar, float fovVerticalRadians)
	{
		if (!mContext || !cmd || renderWidth <= 0 || renderHeight <= 0 || upscaleWidth <= 0 || upscaleHeight <= 0 ||
			upscaleWidth > mDisplayWidth || upscaleHeight > mDisplayHeight)
			return false;

		ffxDispatchDescUpscale d = {};
		d.header.type = FFX_API_DISPATCH_DESC_TYPE_UPSCALE;
		d.commandList = (void*)cmd;
		d.color = ffxApiGetResourceVK((void*)color.image, ffxApiGetImageResourceDescriptionVK(color.image, color.info, 0), FFX_API_RESOURCE_STATE_PIXEL_COMPUTE_READ);
		d.depth = ffxApiGetResourceVK((void*)depth.image, ffxApiGetImageResourceDescriptionVK(depth.image, depth.info, 0), FFX_API_RESOURCE_STATE_PIXEL_COMPUTE_READ);
		d.motionVectors = ffxApiGetResourceVK((void*)motion.image, ffxApiGetImageResourceDescriptionVK(motion.image, motion.info, 0), FFX_API_RESOURCE_STATE_PIXEL_COMPUTE_READ);
		d.output = ffxApiGetResourceVK((void*)output.image, ffxApiGetImageResourceDescriptionVK(output.image, output.info, 0), FFX_API_RESOURCE_STATE_UNORDERED_ACCESS);
		d.jitterOffset = { hw_fsr.jitterX, hw_fsr.jitterY };
		// Motion vectors are stored in normalized UV: pixelSpaceMV = mv * renderSize.
		d.motionVectorScale = { (float)renderWidth, (float)renderHeight };
		d.renderSize = { (uint32_t)renderWidth, (uint32_t)renderHeight };
		d.upscaleSize = { (uint32_t)upscaleWidth, (uint32_t)upscaleHeight };
		d.enableSharpening = false;
		d.sharpness = 0.f;
		d.frameTimeDelta = frameTimeMs;
		d.preExposure = 1.0f;
		d.reset = reset;
		d.cameraNear = zNear;
		d.cameraFar = zFar;
		d.cameraFovAngleVertical = fovVerticalRadians;
		d.viewSpaceToMetersFactor = 1.0f;
		d.flags = 0;

		VkFSRLog("ffxDispatch begin (render %dx%d, reset %d)", renderWidth, renderHeight, reset ? 1 : 0);
		const ffxReturnCode_t rc = mFns.Dispatch(&mContext, &d.header);
		VkFSRLog("ffxDispatch returned %u", (unsigned)rc);
		return rc == FFX_API_RETURN_OK;
	}

private:
	HMODULE mModule = nullptr;
	FsrFunctions mFns = {};
	ffxContext mContext = nullptr;
	int mDisplayWidth = 0;
	int mDisplayHeight = 0;
	int mMaxRenderWidth = 0;
	int mMaxRenderHeight = 0;
	DWORD mLoadError = ERROR_SUCCESS;
	ffxReturnCode_t mCreateError = FFX_API_RETURN_OK;
};

// One upscaler for the Vulkan renderer. Destroy() must run before the VkDevice is released.
inline VkFSR vkFSR;
