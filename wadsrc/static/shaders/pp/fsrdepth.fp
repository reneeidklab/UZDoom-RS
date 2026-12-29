/*
** fsrdepth.fp
**
** Copies the Vulkan depth attachment into a sampled R32F texture for FSR.
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
*/

layout(location=0) in vec2 TexCoord;
layout(location=0) out vec4 FragColor;

layout(binding=0) uniform sampler2D DepthTexture;

void main()
{
	vec2 uv = Offset + TexCoord * Scale;
	ivec2 size = textureSize(DepthTexture, 0);
	ivec2 pixel = clamp(ivec2(uv * vec2(size)), ivec2(0), size - ivec2(1));
	FragColor = vec4(texelFetch(DepthTexture, pixel, 0).r, 0.0, 0.0, 1.0);
}
