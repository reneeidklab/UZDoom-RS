/*
** win32wgpuvideo.h
**
** Video backend Win32 usando wgpu (Rust).
**
**---------------------------------------------------------------------------
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

#pragma once

#include "i_video.h"
#include "win32basevideo.h"
#include "engineerrors.h"

struct WgpuFfiContext;

class CWgpuError : public CEngineError
{
public:
	CWgpuError() : CEngineError() {}
	CWgpuError(const char* message) : CEngineError(message) {}
};

class Win32WgpuVideo : public Win32BaseVideo
{
public:
	// Lança CWgpuError se a superfície ou o adaptador não puderem ser criados.
	Win32WgpuVideo();
	~Win32WgpuVideo();

	void Shutdown() override;
	DFrameBuffer* CreateFrameBuffer() override;

private:
	WgpuFfiContext* mContext = nullptr;
};
