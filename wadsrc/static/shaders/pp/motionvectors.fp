/*
** motionvectors.fp
**
** Camera motion vectors reconstructed from the scene depth buffer.
** Output: RG16F, in normalized scene UV space (prevUV - currentUV).
** Used by the AMD FSR 3 upscaler (Vulkan only).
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

layout(location=0) in vec2 TexCoord;
layout(location=0) out vec4 FragColor;

layout(binding=0) uniform sampler2D DepthTexture;

void main()
{
	// Depth buffer UV for this output texel (the scene may be a sub-rectangle of the buffer).
	vec2 depthUV = Offset + TexCoord * Scale;
	ivec2 texSize = textureSize(DepthTexture, 0);
	ivec2 ipos = clamp(ivec2(depthUV * vec2(texSize)), ivec2(0), texSize - ivec2(1));

	// Raw depth is the Vulkan NDC z in [0, 1] (see lineardepth.fp).
	float depth = texelFetch(DepthTexture, ipos, 0).x;

	mat4 invCurrent = mat4(InvViewProj0, InvViewProj1, InvViewProj2, InvViewProj3);
	mat4 prevViewProj = mat4(PrevViewProj0, PrevViewProj1, PrevViewProj2, PrevViewProj3);

	// Current pixel in NDC, rebuilt into world space with the inverse of the jittered current VP.
	vec2 ndc = TexCoord * 2.0 - 1.0;
	vec4 worldH = invCurrent * vec4(ndc, depth, 1.0);
	vec3 world = worldH.xyz / worldH.w;

	// Same point projected with the previous frame's jittered VP.
	vec4 prevClip = prevViewProj * vec4(world, 1.0);
	if (prevClip.w <= 0.0)
	{
		FragColor = vec4(0.0, 0.0, 0.0, 1.0);
		return;
	}
	vec2 prevUV = (prevClip.xy / prevClip.w) * 0.5 + 0.5;

	// FSR convention: motion from the current pixel to its position in the previous frame.
	// Jitter is included on purpose; FFX_UPSCALE_ENABLE_MOTION_VECTORS_JITTER_CANCELLATION removes it.
	FragColor = vec4(prevUV - TexCoord, 0.0, 1.0);
}
