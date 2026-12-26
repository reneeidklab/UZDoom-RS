/*
** win32wgpuvideo.cpp
**
** Video backend Win32 usando wgpu (Rust).
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#include <windows.h>

#include "win32wgpuvideo.h"
#include "i_mainwindow.h"
#include "common/rendering/wgpu/wgpu_framebuffer.h"
#include "uzdoom_renderer_wgpu.h"
#include "c_cvars.h"

EXTERN_CVAR(Bool, r_wgpu_debug)

Win32WgpuVideo::Win32WgpuVideo()
{
	HWND hwnd = mainwindow.GetHandle();
	if (!hwnd)
		throw CWgpuError("A janela principal não existe");

	RECT rc = { 0 };
	GetClientRect(hwnd, &rc);

	HINSTANCE hinstance = GetModuleHandle(nullptr);

	uzrs_wgpu_set_debug(r_wgpu_debug);
	mContext = uzrs_wgpu_create(hwnd, hinstance, (uint32_t)rc.right, (uint32_t)rc.bottom);
	if (!mContext)
	{
		char reason[512] = { 0 };
		uzrs_wgpu_last_error(reason, sizeof(reason));
		throw CWgpuError(reason[0] ? reason : "Falha ao criar o contexto wgpu");
	}
}

Win32WgpuVideo::~Win32WgpuVideo()
{
	Shutdown();
}

void Win32WgpuVideo::Shutdown()
{
	if (mContext)
	{
		uzrs_wgpu_destroy(mContext);
		mContext = nullptr;
	}
}

DFrameBuffer* Win32WgpuVideo::CreateFrameBuffer()
{
	// Mesma assinatura usada por Win32GLVideo: a base cuida da janela principal.
	return new WgpuRenderDevice(mContext, m_hMonitor, vid_fullscreen);
}
