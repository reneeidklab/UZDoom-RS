#ifndef UZDOOM_RENDERER_WGPU_H
#define UZDOOM_RENDERER_WGPU_H

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/**
 * Marca em `index_buffer` um desenho de lista de triângulos sem índices (DT_Triangles).
 */
#define LIST_MARK UINT32_MAX

/**
 * Marca em `index_buffer` um desenho de céu (FSkyVertex, stride 36).
 */
#define SKY_MARK (UINT32_MAX - 1)

/**
 * Marca em `index_buffer` uma limpeza de profundidade/stencil. `index_offset` guarda os alvos:
 * bit 0 = profundidade (para 1.0), bit 1 = stencil (para 0).
 */
#define CLEAR_MARK (UINT32_MAX - 2)

/**
 * Blend padrão (alpha), empacotado: src = SrcAlpha (2), dst = OneMinusSrcAlpha (3), op = Add (1).
 * Formato do `blend` de RenderState3D: bits 0..8 = fator de origem, 8..16 = fator de destino,
 * 16..24 = operação. Os índices de fator seguem a tabela blendstyles do GL (ver `blend_factor`).
 */
#define DEFAULT_BLEND ((2 | (3 << 8)) | (1 << 16))

/**
 * Contexto opaco criado por `uzrs_wgpu_create`.
 */
typedef struct WgpuFfiContext WgpuFfiContext;

typedef struct WgpuRenderStats {
  uint64_t commands;
  uint64_t draws;
  uint64_t pipeline_changes;
  uint64_t instances;
  uint64_t buffer_writes;
} WgpuRenderStats;

/**
 * Estado 3D de um desenho, enviado pelo C++ (struct C `WgpuRenderStateC`).
 */
typedef struct WgpuRenderStateC {
  bool depth_test;
  bool depth_write;
  uint32_t depth_func;
  float alpha_threshold;
  float model[16];
  float light_level;
  float glob_vis;
  uint32_t pal_light;
  float vertex_color[4];
  uint32_t light_buffer;
  int32_t light_index;
  float dyn_light[3];
  float camera[3];
  bool stencil_test;
  uint32_t stencil_op;
  uint32_t stencil_ref;
  uint32_t color_mask;
  bool depth_far;
  float clip_split[2];
  float clip_height[2];
  float clip_line[4];
  uint32_t blend;
  /**
   * Base de ossos (uBoneIndexBase). -1 = sem skinning.
   */
  int32_t bone_base;
  /**
   * Id do buffer de ossos na GPU (0 = nenhum).
   */
  uint32_t bone_buffer;
  uint32_t material_layers[8];
  uint32_t material_flags;
  float glossiness;
  float specular_level;
  float detail_scale[2];
} WgpuRenderStateC;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * Contadores do último frame enviado ao backend.
 */
bool uzrs_render_stats(const struct WgpuFfiContext *ctx, struct WgpuRenderStats *out);

/**
 * Atualiza a correção de cor e o filtro de texturas usados nos próximos frames.
 */
void uzrs_wgpu_set_video_settings(struct WgpuFfiContext *ctx,
                                  float inv_gamma,
                                  float contrast,
                                  float saturation,
                                  float black,
                                  float white,
                                  int32_t gray_formula,
                                  int32_t texture_filter);

/**
 * Copia a última mensagem de erro para `buffer` (terminada em NUL).
 * Retorna o número de bytes escritos, sem contar o NUL.
 */
uint32_t uzrs_wgpu_last_error(char *buffer, uint32_t capacity);

/**
 * Cria o contexto wgpu para uma janela Win32.
 *
 * Retorna NULL em caso de falha; a causa pode ser lida com `uzrs_wgpu_last_error`.
 */
struct WgpuFfiContext *uzrs_wgpu_create(void *hwnd,
                                        void *hinstance,
                                        uint32_t width,
                                        uint32_t height);

/**
 * Redimensiona a superfície. Ignora dimensões zero (janela minimizada).
 */
void uzrs_wgpu_resize(struct WgpuFfiContext *ctx, uint32_t width, uint32_t height);

/**
 * Executa os comandos 2D pendentes, limpa o frame com a cor dada
 * (componentes em 0.0..1.0) e apresenta.
 */
void uzrs_wgpu_end_frame(struct WgpuFfiContext *ctx, double r, double g, double b, double a);

/**
 * Quantidade de comandos 2D aguardando o próximo `uzrs_wgpu_end_frame`.
 */
uint32_t uzrs_wgpu_pending_commands(struct WgpuFfiContext *ctx);

/**
 * Grava em `out[0..3]`: comandos pendentes, texturas e buffers vivos.
 */
void uzrs_wgpu_debug_stats(struct WgpuFfiContext *ctx, uint32_t *out);

/**
 * Libera o contexto. Aceita NULL.
 */
void uzrs_wgpu_destroy(struct WgpuFfiContext *ctx);

/**
 * Cria um buffer. kind: 0 = vértice, 1 = índice, 2 = dados. Retorna 0 em erro.
 */
uint32_t uzrs_buffer_create(struct WgpuFfiContext *ctx, uint32_t kind, uint64_t size);

/**
 * Envia bytes para um buffer, a partir de `offset`.
 */
void uzrs_buffer_write(struct WgpuFfiContext *ctx,
                       uint32_t id,
                       uint64_t offset,
                       const uint8_t *data,
                       uint64_t len);

/**
 * Recria um buffer em outro tamanho. O conteúdo anterior é perdido.
 */
void uzrs_buffer_resize(struct WgpuFfiContext *ctx, uint32_t id, uint64_t size);

void uzrs_buffer_destroy(struct WgpuFfiContext *ctx, uint32_t id);

/**
 * Cria uma textura RGBA8 (`width * height * 4` bytes). Retorna 0 em erro.
 */
uint32_t uzrs_texture_create(struct WgpuFfiContext *ctx,
                             uint32_t width,
                             uint32_t height,
                             const uint8_t *rgba);

void uzrs_texture_destroy(struct WgpuFfiContext *ctx, uint32_t id);

/**
 * Registra um desenho indexado de triângulos para o próximo `uzrs_wgpu_end_frame`.
 *
 * - `texture` 0 usa a textura branca.
 * - `scissor` aponta para 4 inteiros (x, y, w, h, origem inferior esquerda) ou NULL.
 * - `blend` 0 = alpha, 1 = aditivo.
 * - `projection` aponta para 32 floats: projeção e view, duas matrizes 4x4 em ordem de coluna.
 */
void uzrs_draw2d_indexed(struct WgpuFfiContext *ctx,
                         uint32_t vertex_buffer,
                         uint32_t index_buffer,
                         uint32_t texture,
                         uint32_t index_offset,
                         uint32_t index_count,
                         int32_t base_vertex,
                         const int32_t *scissor,
                         uint32_t blend,
                         const float *projection);

/**
 * Como `uzrs_draw3d_indexed`, mas com a caixa dos vértices do desenho, em espaço do mundo.
 * `bounds` aponta para 6 floats: mínimo (x, y, z) e máximo (x, y, z). Um desenho fora do
 * frustum da câmera é descartado antes de ir para a GPU.
 */
void uzrs_draw3d_indexed_bounded(struct WgpuFfiContext *ctx,
                                 uint32_t vertex_buffer,
                                 uint32_t index_buffer,
                                 uint32_t texture,
                                 uint32_t index_offset,
                                 uint32_t index_count,
                                 int32_t base_vertex,
                                 const float *projection,
                                 const float *bounds);

/**
 * Registra um desenho do mundo usando FFlatVertex (stride de 32 bytes).
 */
void uzrs_draw3d_indexed(struct WgpuFfiContext *ctx,
                         uint32_t vertex_buffer,
                         uint32_t index_buffer,
                         uint32_t texture,
                         uint32_t index_offset,
                         uint32_t index_count,
                         int32_t base_vertex,
                         const float *projection);

void uzrs_draw3d_model_indexed(struct WgpuFfiContext *ctx,
                               uint32_t vertex_buffer,
                               uint32_t index_buffer,
                               uint32_t texture,
                               uint32_t index_offset,
                               uint32_t index_count,
                               int32_t base_vertex,
                               const float *projection);

void uzrs_draw3d(struct WgpuFfiContext *ctx,
                 uint32_t vertex_buffer,
                 uint32_t texture,
                 uint32_t vertex_offset,
                 uint32_t vertex_count,
                 bool strip,
                 const float *projection);

/**
 * Linhas 2D (automapa, DT_Lines). Usa o pipeline de linhas no render.
 */
void uzrs_draw2d_lines_indexed(struct WgpuFfiContext *ctx,
                               uint32_t vertex_buffer,
                               uint32_t index_buffer,
                               uint32_t texture,
                               uint32_t index_offset,
                               uint32_t index_count,
                               int32_t base_vertex,
                               const int32_t *scissor,
                               const float *projection);

/**
 * Céu (FSkyVertex, stride 36). `strip` = strip; senão lista/fan.
 */
void uzrs_draw3d_sky(struct WgpuFfiContext *ctx,
                     uint32_t vertex_buffer,
                     uint32_t texture,
                     uint32_t vertex_offset,
                     uint32_t vertex_count,
                     bool strip,
                     const float *projection);

/**
 * Lista de triângulos sem índices (DT_Triangles): usa a faixa de vértices diretamente.
 */
void uzrs_draw3d_list(struct WgpuFfiContext *ctx,
                      uint32_t vertex_buffer,
                      uint32_t texture,
                      uint32_t vertex_offset,
                      uint32_t vertex_count,
                      const float *projection);

/**
 * Registra uma limpeza de profundidade e/ou stencil no meio do frame.
 * `targets`: bit 0 = profundidade (para 1.0), bit 1 = stencil (para 0).
 */
void uzrs_draw3d_clear(struct WgpuFfiContext *ctx, uint32_t targets);

/**
 * Define o estado 3D dos próximos desenhos (profundidade, alpha, modelo, luz e cor).
 */
void uzrs_set_render_state(struct WgpuFfiContext *ctx, const struct WgpuRenderStateC *state);

/**
 * Loads an MD3 animation and allocates its GPU vertex/index buffers.
 */
uint32_t uzrs_md3_create(struct WgpuFfiContext *ctx,
                         const char *name,
                         const uint8_t *data,
                         uint64_t len,
                         float fps);

void uzrs_md3_advance(struct WgpuFfiContext *ctx, uint32_t id, float seconds);

void uzrs_md3_draw(struct WgpuFfiContext *ctx,
                   uint32_t id,
                   uint32_t texture,
                   const float *projection);

void uzrs_md3_destroy(struct WgpuFfiContext *ctx, uint32_t id);

/**
 * Desenha dois frames já residentes na GPU.
 */
void uzrs_draw3d_model_frame_indexed(struct WgpuFfiContext *ctx,
                                     uint32_t vertex_buffer,
                                     uint32_t index_buffer,
                                     uint32_t texture,
                                     uint32_t index_offset,
                                     uint32_t index_count,
                                     int32_t first_vertex,
                                     int32_t next_vertex,
                                     float interpolation,
                                     const float *projection);

/**
 * Desenha instâncias de um MD3 com matrizes 4x4 em ordem de coluna.
 * A animação atual é compartilhada pelas instâncias.
 */
void uzrs_md3_draw_instanced(struct WgpuFfiContext *ctx,
                             uint32_t id,
                             uint32_t texture,
                             const float *projection,
                             const float *matrices,
                             uint32_t count);

/**
 * Cria uma textura BGRA8 com níveis de mip opcionais.
 */
uint32_t uzrs_texture_create_bgra(struct WgpuFfiContext *ctx,
                                  uint32_t width,
                                  uint32_t height,
                                  const uint8_t *pixels,
                                  bool mipmap);

/**
 * Controla os diagnósticos do backend.
 */
void uzrs_wgpu_set_debug(bool enabled);

/**
 * Lista de triângulos de modelo sem index buffer, usada por OBJ e outros modelos.
 */
void uzrs_draw3d_model_arrays(struct WgpuFfiContext *ctx,
                              uint32_t vertex_buffer,
                              uint32_t texture,
                              int32_t first_vertex,
                              int32_t next_vertex,
                              uint32_t count,
                              float interpolation,
                              const float *projection);

/**
 * Define a resolução interna e o retângulo de apresentação em pixels da janela.
 */
void uzrs_wgpu_set_render_size(struct WgpuFfiContext *ctx,
                               uint32_t width,
                               uint32_t height,
                               int32_t left,
                               int32_t top,
                               uint32_t out_width,
                               uint32_t out_height,
                               bool linear);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* UZDOOM_RENDERER_WGPU_H */
