/* One GLES 2 textured quad with a pixel-aware signed-distance edge. */
#include <stdint.h>
#include <stdlib.h>

typedef void *(*proc_loader)(const char *);
typedef int (*bind_texture)(void *, float *, float *);
typedef int (*flush_renderer)(void *);

#define GL_FUNCTIONS(X) \
 X(unsigned, CreateShader, (unsigned)) \
 X(void, ShaderSource, (unsigned, int, const char *const *, const int *)) \
 X(void, CompileShader, (unsigned)) \
 X(void, GetShaderiv, (unsigned, unsigned, int *)) \
 X(void, DeleteShader, (unsigned)) \
 X(unsigned, CreateProgram, (void)) \
 X(void, AttachShader, (unsigned, unsigned)) \
 X(void, BindAttribLocation, (unsigned, unsigned, const char *)) \
 X(void, LinkProgram, (unsigned)) \
 X(void, GetProgramiv, (unsigned, unsigned, int *)) \
 X(void, DeleteProgram, (unsigned)) \
 X(int, GetUniformLocation, (unsigned, const char *)) \
 X(void, GetIntegerv, (unsigned, int *)) \
 X(void, GetVertexAttribiv, (unsigned, unsigned, int *)) \
 X(void, GetVertexAttribPointerv, (unsigned, unsigned, void **)) \
 X(unsigned char, IsEnabled, (unsigned)) \
 X(void, UseProgram, (unsigned)) \
 X(void, ActiveTexture, (unsigned)) \
 X(void, BindTexture, (unsigned, unsigned)) \
 X(void, GenTextures, (int, unsigned *)) \
 X(void, DeleteTextures, (int, const unsigned *)) \
 X(void, TexParameteri, (unsigned, unsigned, int)) \
 X(void, TexImage2D, (unsigned, int, int, int, int, int, unsigned, unsigned, const void *)) \
 X(void, TexSubImage2D, (unsigned, int, int, int, int, int, unsigned, unsigned, const void *)) \
 X(void, PixelStorei, (unsigned, int)) \
 X(unsigned, GetError, (void)) \
 X(void, BindBuffer, (unsigned, unsigned)) \
 X(void, Enable, (unsigned)) \
 X(void, Disable, (unsigned)) \
 X(void, BlendFuncSeparate, (unsigned, unsigned, unsigned, unsigned)) \
 X(void, BlendEquationSeparate, (unsigned, unsigned)) \
 X(void, EnableVertexAttribArray, (unsigned)) \
 X(void, DisableVertexAttribArray, (unsigned)) \
 X(void, VertexAttribPointer, (unsigned, int, unsigned, unsigned char, int, const void *)) \
 X(void, Uniform1i, (int, int)) \
 X(void, Uniform2f, (int, float, float)) \
 X(void, Uniform4fv, (int, int, const float *)) \
 X(void, DrawArrays, (unsigned, int, int))

struct ux_circle {
#define FIELD(ret, id, args) ret (*id) args;
    GL_FUNCTIONS(FIELD)
#undef FIELD
    unsigned program;
    int bounds, edges, shape, uv, color, mode, sampler;
};

static const char vertex_shader[] =
    "attribute vec2 a_pos; uniform vec4 u_bounds; uniform mediump vec2 u_edges; varying mediump vec2 p;"
    "void main(){p=a_pos*(0.5+u_edges.x);"
    "gl_Position=vec4(u_bounds.xy+a_pos*u_bounds.zw,0.0,1.0);}";
static const char fragment_shader[] =
    "precision mediump float; varying mediump vec2 p; uniform vec2 u_edges;"
    "uniform vec4 u_uv; uniform vec4 u_color; uniform int u_mode; uniform sampler2D u_texture; uniform vec2 u_shape;"
    "void main(){float d=length(p); float w=u_edges.x;"
    "float coverage=1.0-smoothstep(0.5-w,0.5+w,d);"
    "if(u_mode==1) coverage*=smoothstep(u_edges.y-w,u_edges.y+w,d);"
    "if(u_mode==3){vec2 size=vec2(1.0,u_shape.x); float r=u_shape.y;"
    "vec2 q=abs(p*size)-(size*0.5-vec2(r));"
    "float edge=length(max(q,0.0))+min(max(q.x,q.y),0.0)-r;"
    "coverage=1.0-smoothstep(-w,w,edge);}"
    "vec4 c=u_color; if(u_mode>=2) c=texture2D(u_texture,mix(u_uv.xy,u_uv.zw,"
    "clamp(vec2(p.x,-p.y)+vec2(0.5),0.0,1.0))); gl_FragColor=vec4(c.rgb,c.a*coverage);}";

static unsigned shader(struct ux_circle *s, unsigned type, const char *source) {
    unsigned id = s->CreateShader(type);
    if (!id) return 0;
    s->ShaderSource(id, 1, &source, NULL);
    s->CompileShader(id);
    int ok = 0;
    s->GetShaderiv(id, 0x8b81, &ok);
    if (!ok) { s->DeleteShader(id); return 0; }
    return id;
}

static int load_gl(struct ux_circle *s, proc_loader load) {
#define LOAD(ret, id, args) do { s->id = (ret (*) args)load("gl" #id); if (!s->id) return 0; } while (0);
    GL_FUNCTIONS(LOAD)
#undef LOAD
    return 1;
}

static int link_quad(struct ux_circle *s, const char *vs, const char *fs, int video) {
    unsigned vert = shader(s, 0x8b31, vs);
    unsigned frag = shader(s, 0x8b30, fs);
    int ok = 0;
    if (vert && frag) {
        s->program = s->CreateProgram();
        if (s->program) {
            s->AttachShader(s->program, vert);
            s->AttachShader(s->program, frag);
            s->BindAttribLocation(s->program, 0, "a_pos");
            if (video) s->BindAttribLocation(s->program, 1, "a_uv");
            s->LinkProgram(s->program);
            s->GetProgramiv(s->program, 0x8b82, &ok);
        }
    }
    if (vert) s->DeleteShader(vert);
    if (frag) s->DeleteShader(frag);
    return ok;
}

struct ux_circle *ux_circle_create(proc_loader load) {
    struct ux_circle *s = calloc(1, sizeof(*s));
    if (!s) return NULL;
    if (!load_gl(s, load) || !link_quad(s, vertex_shader, fragment_shader, 0)) goto fail;
    s->bounds = s->GetUniformLocation(s->program, "u_bounds");
    s->edges = s->GetUniformLocation(s->program, "u_edges");
    s->shape = s->GetUniformLocation(s->program, "u_shape");
    s->uv = s->GetUniformLocation(s->program, "u_uv");
    s->color = s->GetUniformLocation(s->program, "u_color");
    s->mode = s->GetUniformLocation(s->program, "u_mode");
    s->sampler = s->GetUniformLocation(s->program, "u_texture");
    return s;
fail:
    if (s->program) s->DeleteProgram(s->program);
    free(s);
    return NULL;
}

void ux_circle_destroy(struct ux_circle *s) {
    if (!s) return;
    s->DeleteProgram(s->program);
    free(s);
}

static int draw_shape(struct ux_circle *s, flush_renderer flush, void *renderer,
                   bind_texture bind, void *texture, const float *rect,
                   const float *uv, const float *color, float stroke, float radius) {
    if (flush && flush(renderer) != 0) return 0;
    int viewport[4];
    s->GetIntegerv(0x0ba2, viewport);
    if (viewport[2] <= 0 || viewport[3] <= 0 || rect[2] <= 0 || rect[3] <= 0) return 0;
    int old_program, old_buffer, old_active, old_texture, enabled, size, type, normalized, stride, buffer;
    int blend[6];
    void *pointer;
    unsigned char blend_enabled = s->IsEnabled(0x0be2);
    s->GetIntegerv(0x8b8d, &old_program);
    s->GetIntegerv(0x8894, &old_buffer);
    s->GetIntegerv(0x84e0, &old_active);
    s->GetIntegerv(0x80c9, &blend[0]); s->GetIntegerv(0x80c8, &blend[1]);
    s->GetIntegerv(0x80cb, &blend[2]); s->GetIntegerv(0x80ca, &blend[3]);
    s->GetIntegerv(0x8009, &blend[4]); s->GetIntegerv(0x883d, &blend[5]);
    s->GetVertexAttribiv(0, 0x8622, &enabled);
    s->GetVertexAttribiv(0, 0x8623, &size);
    s->GetVertexAttribiv(0, 0x8625, &type);
    s->GetVertexAttribiv(0, 0x886a, &normalized);
    s->GetVertexAttribiv(0, 0x8624, &stride);
    s->GetVertexAttribiv(0, 0x889f, &buffer);
    s->GetVertexAttribPointerv(0, 0x8645, &pointer);
    s->ActiveTexture(0x84c0);
    s->GetIntegerv(0x8069, &old_texture);
    float tex_x = 1.0f, tex_y = 1.0f;
    if (texture && bind(texture, &tex_x, &tex_y) != 0) {
        s->BindTexture(0x0de1, old_texture);
        s->ActiveTexture(old_active);
        return 0;
    }
    float crop[4] = { uv[0] * tex_x, uv[1] * tex_y, uv[2] * tex_x, uv[3] * tex_y };
    float aa = 0.65f * 1920.0f / viewport[2] / rect[2];
    float scale = 1.0f + 2.0f * aa;
    float bounds[4] = {
        (rect[0] + rect[2] * 0.5f) / 960.0f - 1.0f,
        1.0f - (rect[1] + rect[3] * 0.5f) / 540.0f,
        rect[2] / 1920.0f * scale, rect[3] / 1080.0f * scale,
    };
    float quad[8] = {-1,-1, 1,-1, -1,1, 1,1};
    s->UseProgram(s->program);
    s->Uniform4fv(s->bounds,1,bounds);
    s->Uniform2f(s->edges,aa,0.5f-stroke/rect[2]);
    s->Uniform4fv(s->uv,1,crop);
    s->Uniform4fv(s->color,1,color);
    s->Uniform2f(s->shape,rect[3]/rect[2],radius/rect[2]);
    s->Uniform1i(s->mode, radius > 0 ? 3 : texture ? 2 : stroke > 0 ? 1 : 0);
    s->Uniform1i(s->sampler,0);
    s->Enable(0x0be2);
    s->BlendEquationSeparate(0x8006,0x8006);
    s->BlendFuncSeparate(0x0302,0x0303,1,0x0303);
    s->BindBuffer(0x8892,0);
    s->EnableVertexAttribArray(0);
    s->VertexAttribPointer(0,2,0x1406,0,0,quad);
    s->DrawArrays(0x0005,0,4);
    s->BindBuffer(0x8892,buffer);
    s->VertexAttribPointer(0,size,type,(unsigned char)normalized,stride,pointer);
    if (!enabled) s->DisableVertexAttribArray(0);
    s->BindBuffer(0x8892,old_buffer);
    s->BlendEquationSeparate(blend[4],blend[5]);
    s->BlendFuncSeparate(blend[0],blend[1],blend[2],blend[3]);
    if (!blend_enabled) s->Disable(0x0be2);
    s->BindTexture(0x0de1,old_texture);
    s->ActiveTexture(old_active);
    s->UseProgram(old_program);
    return 1;
}

int ux_circle_draw(struct ux_circle *s, flush_renderer flush, void *renderer,
                   bind_texture bind, void *texture, const float *rect,
                   const float *uv, const float *color, float stroke) {
    return draw_shape(s, flush, renderer, bind, texture, rect, uv, color, stroke, 0);
}

int ux_round_draw(struct ux_circle *s, flush_renderer flush, void *renderer,
                  bind_texture bind, void *texture, const float *rect,
                  const float *uv, const float *color, float radius) {
    return draw_shape(s, flush, renderer, bind, texture, rect, uv, color, 0, radius);
}

struct ux_yuv {
    struct ux_circle gl;
    unsigned textures[3];
    int widths[3], heights[3];
    int color, chroma, coefficients;
};

static const char yuv_vertex[] =
    "attribute vec2 a_pos; attribute vec2 a_uv; varying mediump vec2 uv;"
    "void main(){uv=a_uv;gl_Position=vec4(a_pos,0.0,1.0);}";
static const char yuv_fragment[] =
    "precision mediump float; varying mediump vec2 uv;"
    "uniform sampler2D luma,u,v; uniform vec4 color,chroma,coefficients;"
    "void main(){vec2 c=uv*chroma.xy+chroma.zw;"
    "float y=(texture2D(luma,uv).r-color.x)*color.y;"
    "float b=(texture2D(u,c).r-color.z)*color.w;"
    "float r=(texture2D(v,c).r-color.z)*color.w;"
    "gl_FragColor=vec4(y+coefficients.x*r, y-coefficients.y*b-coefficients.z*r, y+coefficients.w*b,1.0);}";

struct ux_yuv *ux_yuv_create(proc_loader load) {
    struct ux_yuv *s = calloc(1, sizeof(*s));
    if (!s) return NULL;
    struct ux_circle *gl = &s->gl;
    if (!load_gl(gl, load) || !link_quad(gl, yuv_vertex, yuv_fragment, 1)) {
        if (gl->program) gl->DeleteProgram(gl->program);
        free(s);
        return NULL;
    }
    int old;
    gl->GetIntegerv(0x8b8d, &old);
    gl->UseProgram(gl->program);
    const char *planes[] = {"luma", "u", "v"};
    for (int i = 0; i < 3; i++) gl->Uniform1i(gl->GetUniformLocation(gl->program, planes[i]), i);
    gl->UseProgram(old);
    s->color = gl->GetUniformLocation(gl->program, "color");
    s->chroma = gl->GetUniformLocation(gl->program, "chroma");
    s->coefficients = gl->GetUniformLocation(gl->program, "coefficients");
    return s;
}

void ux_yuv_clear(struct ux_yuv *s) {
    if (s->textures[0]) s->gl.DeleteTextures(3, s->textures);
    for (int p = 0; p < 3; ++p) {
        s->textures[p] = 0;
        s->widths[p] = s->heights[p] = 0;
    }
}

void ux_yuv_destroy(struct ux_yuv *s) {
    if (!s) return;
    ux_yuv_clear(s);
    s->gl.DeleteProgram(s->gl.program);
    free(s);
}

struct attribute_state {
    int enabled, size, type, normalized, stride, buffer;
    void *pointer;
};

int ux_yuv_draw(struct ux_yuv *s, flush_renderer flush, void *renderer,
                const uint8_t *const *planes, int width, int height, int layout, int flags,
                const float *rect, int turns, int mirrored) {
    if (flush && flush(renderer) != 0) return 0;
    struct ux_circle *gl = &s->gl;
    int program, buffer, active, bindings[3], alignment;
    int blend = gl->IsEnabled(0x0be2);
    gl->GetIntegerv(0x8b8d, &program);
    gl->GetIntegerv(0x8894, &buffer);
    gl->GetIntegerv(0x84e0, &active);
    gl->GetIntegerv(0x0cf5, &alignment);
    struct attribute_state attributes[2];
    for (unsigned i = 0; i < 2; ++i) {
        struct attribute_state *a = &attributes[i];
        gl->GetVertexAttribiv(i, 0x8622, &a->enabled);
        gl->GetVertexAttribiv(i, 0x8623, &a->size);
        gl->GetVertexAttribiv(i, 0x8625, &a->type);
        gl->GetVertexAttribiv(i, 0x886a, &a->normalized);
        gl->GetVertexAttribiv(i, 0x8624, &a->stride);
        gl->GetVertexAttribiv(i, 0x889f, &a->buffer);
        gl->GetVertexAttribPointerv(i, 0x8645, &a->pointer);
    }
    gl->GetError();
    gl->PixelStorei(0x0cf5, 1);
    if (!s->textures[0]) gl->GenTextures(3, s->textures);
    int sx = layout == 3 ? 1 : 2, sy = layout == 1 ? 2 : 1;
    int cw = (width + sx - 1) / sx, ch = (height + sy - 1) / sy;
    for (unsigned p = 0; p < 3; ++p) {
        gl->ActiveTexture(0x84c0 + p);
        gl->GetIntegerv(0x8069, &bindings[p]);
        gl->BindTexture(0x0de1, s->textures[p]);
        if (!planes) continue;
        int w = p ? cw : width, h = p ? ch : height;
        if (s->widths[p] != w || s->heights[p] != h) {
            gl->TexParameteri(0x0de1, 0x2800, 0x2601);
            gl->TexParameteri(0x0de1, 0x2801, 0x2601);
            gl->TexParameteri(0x0de1, 0x2802, 0x812f);
            gl->TexParameteri(0x0de1, 0x2803, 0x812f);
            gl->TexImage2D(0x0de1, 0, 0x1909, w, h, 0, 0x1909, 0x1401, planes[p]);
            s->widths[p] = w; s->heights[p] = h;
        } else {
            gl->TexSubImage2D(0x0de1, 0, 0, 0, w, h, 0x1909, 0x1401, planes[p]);
        }
    }
    float vertices[16];
    for (int i = 0; i < 4; ++i) {
        float u = (float)(i & 1), v = (float)(i >> 1);
        float x = (u - 0.5f) * rect[2], y = (v - 0.5f) * rect[3];
        for (int n = 0; n < turns; ++n) { float old = x; x = -y; y = old; }
        vertices[i * 4] = (rect[0] + rect[2] * 0.5f + x) / 960.0f - 1.0f;
        vertices[i * 4 + 1] = 1.0f - (rect[1] + rect[3] * 0.5f + y) / 540.0f;
        vertices[i * 4 + 2] = mirrored ? 1.0f - u : u;
        vertices[i * 4 + 3] = v;
    }
    float color[] = {flags & 1 ? 0 : 16.f/255.f, flags & 1 ? 1 : 255.f/219.f, 128.f/255.f, flags & 1 ? 1 : 255.f/224.f};
    static const float coefficients[][4] = {{1.402f,0.344136f,0.714136f,1.772f}, {1.5748f,0.187324f,0.468124f,1.8556f}};
    float vertical = ((flags >> 3) & 3) == 1 ? 0.5f : ((flags >> 3) & 3) == 2 ? -0.5f : 0;
    float chroma[] = {(float)width / (sx*cw), (float)height / (sy*ch),
                      sx == 2 && flags & 4 ? 0.5f/(sx*cw) : 0, sy == 2 ? vertical/(sy*ch) : 0};
    gl->UseProgram(gl->program);
    gl->Uniform4fv(s->color, 1, color);
    gl->Uniform4fv(s->chroma, 1, chroma);
    gl->Uniform4fv(s->coefficients, 1, coefficients[(flags >> 1) & 1]);
    gl->Disable(0x0be2);
    gl->BindBuffer(0x8892, 0);
    for (unsigned i = 0; i < 2; ++i) {
        gl->EnableVertexAttribArray(i);
        gl->VertexAttribPointer(i, 2, 0x1406, 0, 4 * sizeof(float), vertices + i * 2);
    }
    gl->DrawArrays(0x0005, 0, 4);
    int ok = gl->GetError() == 0;
    for (unsigned i = 0; i < 2; ++i) {
        struct attribute_state *a = &attributes[i];
        gl->BindBuffer(0x8892, a->buffer);
        gl->VertexAttribPointer(i, a->size, a->type, (unsigned char)a->normalized, a->stride, a->pointer);
        if (!a->enabled) gl->DisableVertexAttribArray(i);
    }
    gl->BindBuffer(0x8892, buffer);
    if (blend) gl->Enable(0x0be2);
    for (unsigned p = 0; p < 3; ++p) {
        gl->ActiveTexture(0x84c0 + p);
        gl->BindTexture(0x0de1, bindings[p]);
    }
    gl->ActiveTexture(active);
    gl->PixelStorei(0x0cf5, alignment);
    gl->UseProgram(program);
    return ok;
}
