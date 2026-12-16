#!/usr/bin/env python3
"""Read back the actual native circle shader in a Windows ANGLE ES 2 pbuffer."""
import ctypes as c
import os
from pathlib import Path
import sys

I, U, P, F = c.c_int, c.c_uint, c.c_void_p, c.c_float


def fn(dll, name, result, *args):
    method = getattr(dll, name)
    method.restype, method.argtypes = result, args
    return method


def main():
    directory = Path(sys.argv[2]).resolve()
    with os.add_dll_directory(str(directory)):
        egl = c.CDLL(str(directory/"libEGL.dll"))
        gl = c.CDLL(str(directory/"libGLESv2.dll"))
        bridge = c.CDLL(str(Path(sys.argv[1]).resolve()))
    proc = fn(egl,"eglGetProcAddress",P,c.c_char_p)
    platform = c.CFUNCTYPE(P,U,P,c.POINTER(I))(proc(b"eglGetPlatformDisplayEXT"))
    display = platform(0x3202,None,(I*5)(0x3203,0x3208,0x3209,0x320B,0x3038))
    major, minor = I(), I()
    assert fn(egl,"eglInitialize",U,P,c.POINTER(I),c.POINTER(I))(display,c.byref(major),c.byref(minor))
    assert fn(egl,"eglBindAPI",U,U)(0x30a0)
    config, matched = P(), I()
    params = (I*13)(0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8,0x3038)
    assert fn(egl,"eglChooseConfig",U,P,c.POINTER(I),c.POINTER(P),I,c.POINTER(I))(display,params,c.byref(config),1,c.byref(matched))
    assert matched.value
    surface = fn(egl,"eglCreatePbufferSurface",P,P,P,c.POINTER(I))(display,config,(I*5)(0x3057,192,0x3056,108,0x3038))
    context = fn(egl,"eglCreateContext",P,P,P,P,c.POINTER(I))(display,config,None,(I*3)(0x3098,2,0x3038))
    assert surface and context and fn(egl,"eglMakeCurrent",U,P,P,P,P)(display,surface,surface,context)
    query = fn(egl,"eglQuerySurface",U,P,P,I,c.POINTER(I))
    for key, expected in ((0x3057, 192), (0x3056, 108)):
        value = I()
        assert query(display,surface,key,c.byref(value)) and value.value == expected, value.value
    renderbuffer, framebuffer = U(), U()
    fn(gl,"glGenRenderbuffers",None,I,c.POINTER(U))(1,c.byref(renderbuffer))
    fn(gl,"glBindRenderbuffer",None,U,U)(0x8d41,renderbuffer)
    fn(gl,"glRenderbufferStorage",None,U,U,I,I)(0x8d41,0x8056,192,108)
    fn(gl,"glGenFramebuffers",None,I,c.POINTER(U))(1,c.byref(framebuffer))
    fn(gl,"glBindFramebuffer",None,U,U)(0x8d40,framebuffer)
    fn(gl,"glFramebufferRenderbuffer",None,U,U,U,U)(0x8d40,0x8ce0,0x8d41,renderbuffer)
    assert fn(gl,"glCheckFramebufferStatus",U,U)(0x8d40) == 0x8cd5
    fn(gl,"glViewport",None,I,I,I,I)(0,0,192,108)
    fn(gl,"glClearColor",None,F,F,F,F)(0,0,1,1)
    fn(gl,"glClear",None,U)(0x4000)
    baseline = (c.c_ubyte*4)()
    fn(gl,"glReadPixels",None,I,I,I,I,U,U,P)(0,0,1,1,0x1908,0x1401,baseline)
    assert tuple(baseline) == (0,0,255,255), tuple(baseline)
    tex = U()
    fn(gl,"glGenTextures",None,I,c.POINTER(U))(1,c.byref(tex))
    bind_texture=fn(gl,"glBindTexture",None,U,U)
    bind_texture(0x0de1,tex)
    for param,val in ((0x2800,0x2601),(0x2801,0x2601),(0x2802,0x812f),(0x2803,0x812f)):
        fn(gl,"glTexParameteri",None,U,U,I)(0x0de1,param,val)
    pixels = (c.c_ubyte*64)(*([255,0,0,255]*8+[0,255,0,255]*8))
    fn(gl,"glTexImage2D",None,U,I,I,I,I,I,U,U,P)(0x0de1,0,0x1908,4,4,0,0x1908,0x1401,pixels)

    @c.CFUNCTYPE(P,c.c_char_p)
    def load(name):
        return proc(name) or c.cast(getattr(gl,name.decode()),P).value

    @c.CFUNCTYPE(I,P,c.POINTER(F),c.POINTER(F))
    def bind(handle,w,h):
        bind_texture(0x0de1,handle)
        w[0] = h[0] = 1.0
        return 0

    circle = fn(bridge,"ux_circle_create",P,P)(load)
    assert circle, "Shader compilation failed"
    draw = fn(bridge,"ux_circle_draw",I,P,P,P,P,P,P,P,P,F)
    uv, white = (F*4)(0,0,1,1), (F*4)(1,1,1,1)
    assert draw(circle,None,None,bind,tex.value,(F*4)(545.25,172.5,750,750),uv,white,0)
    data = (c.c_ubyte*(192*108*4))()
    read = fn(gl,"glReadPixels",None,I,I,I,I,U,U,P)
    error = fn(gl,"glGetError",U)
    assert (status := error()) == 0, f"After circle draw: {status:#x}"
    read(0,0,192,108,0x1908,0x1401,data)
    assert (status := error()) == 0, f"After RGBA readback: {status:#x}"
    def pixel(x,y):
        at=(y*192+x)*4
        return tuple(data[at:at+4])
    assert pixel(92,75)==(255,0,0,255), [pixel(*it) for it in ((92,75), (92,33), (56,15), (0,0))]
    assert pixel(92,33)==(0,255,0,255), pixel(92,33)
    assert pixel(56,15)==(0,0,255,255)
    mixed = sum(0 < pixel(x,y)[2] < 255 for x in range(192) for y in range(108))
    assert mixed >= 150
    assert draw(circle,None,None,bind,None,(F*4)(500,127,840,840),uv,white,32)
    read(0,0,192,108,0x1908,0x1401,data)
    assert pixel(92,75)==(255,0,0,255)
    assert fn(gl,"glGetError",U)()==0
    fn(gl,"glClear",None,U)(0x4000)
    rounded = fn(bridge,"ux_round_draw",I,P,P,P,P,P,P,P,P,F)
    assert rounded(circle,None,None,bind,tex.value,(F*4)(310.0,268.0,1300.0,534.0),uv,white,165.)
    read(0,0,192,108,0x1908,0x1401,data)
    assert pixel(32,79) == (0,0,255,255), pixel(32,79)
    assert pixel(95,65) == (255,0,0,255), pixel(95,65)
    assert pixel(95,37) == (0,255,0,255), pixel(95,37)
    assert sum(0 < pixel(x,y)[2] < 255 for x in range(192) for y in range(108)) > 12
    fn(bridge,"ux_circle_destroy",None,P)(circle)
    video = fn(bridge, "ux_yuv_create", P, P)(load)
    assert video, "YUV shader compilation failed"
    draw_video = fn(bridge, "ux_yuv_draw", I, P, P, P, c.POINTER(P), I, I, I, I, P, I, I)
    bounds = (F*4)(360,180,1200,720)
    def planes(y, u, v):
        return (P*3)(*(c.cast(data, P) for data in (y,u,v)))
    for layout, area in ((1,4),(2,8),(3,16)):
        for full in (0,1):
            for bt709 in (0,1):
                level, cb, cr = 110, 63, 193
                data_y = (c.c_uint8*16)(*([level]*16))
                data_u = (c.c_uint8*area)(*([cb]*area))
                data_v = (c.c_uint8*area)(*([cr]*area))
                flags = full | bt709 << 1
                assert draw_video(video,None,None,planes(data_y,data_u,data_v),4,4,layout,flags,bounds,0,0)
                read(0,0,192,108,0x1908,0x1401,data)
                y = level / 255 if full else (level-16) / 219
                u, v = ((n-128) / (255 if full else 224) for n in (cb,cr))
                r_gain,g_u,g_v,b_gain = (1.5748,.187324,.468124,1.8556) if bt709 else (1.402,.344136,.714136,1.772)
                expected = tuple(round(max(0,min(1,k))*255) for k in (y+r_gain*v,y-g_u*u-g_v*v,y+b_gain*u))
                actual = pixel(96,54)[:3]
                assert all(abs(a-b)<=10 for a,b in zip(actual,expected)), (layout, flags, actual, expected)
    y = (c.c_uint8*16)(*([220,220,32,32]*2+[32]*8))
    u = v = (c.c_uint8*4)(*([128]*4))
    for turns, mirror, marker in ((0,0,(73,74)), (1,0,(117,80)), (2,0,(119,34)), (3,0,(75,27)), (0,1,(119,74))):
        assert draw_video(video,None,None,planes(y,u,v),4,4,1,1,bounds,turns,mirror)
        read(0,0,192,108,0x1908,0x1401,data)
        assert pixel(*marker)[0] > 170, (turns,mirror,marker,pixel(*marker))
    assert draw_video(video,None,None,None,4,4,1,1,bounds,0,1), "Redraw should reuse uploaded planes"
    fn(bridge,"ux_yuv_destroy",None,P)(video)
    assert error() == 0
    print("GLES 2 video shader passed planar 4:2:0, 4:2:2 and 4:4:4 readback, both ranges and matrices, quarter turns, reflection and texture reuse.")
    fn(egl,"eglMakeCurrent",U,P,P,P,P)(display,None,None,None)
    fn(egl,"eglDestroyContext",U,P,P)(display,context)
    fn(egl,"eglDestroySurface",U,P,P)(display,surface)
    fn(egl,"eglTerminate",U,P)(display)
    print(f"EGL {major.value}.{minor.value} GLES 2 pbuffer: circle and rounded-rectangle shaders, fractional edges, clipped corners and texture orientation passed ({mixed} circle edge pixels).")


if __name__ == "__main__":
    main()
