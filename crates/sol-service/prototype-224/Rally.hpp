// Original #224 Direct3D game fixture. Move the mouse inside the window to take over.
#include <algorithm>
#include <array>
#include <cstdint>
struct Rally {
    using Color = uint32_t;
    static constexpr int width = 192, height = 128;
    std::array<Color,width*height> pixels{};
    int ballX = 87, ballY = 76, vx = 2, vy = -2, paddle = 96, hits = 0;
    bool manual = false;
    void move(int x) {
        manual = true;
        paddle = std::clamp(x,21,171);
    }
    void rect(int x,int y,int w,int h,Color c) {
        for (int j=y;j<y+h;++j) std::fill_n(pixels.begin()+j*width+x,w,c);
    }
    void draw(ID3D11DeviceContext* context,ID3D11Texture2D* target) {
        if (!manual) paddle = std::clamp(paddle + std::clamp(ballX-paddle,-3,3),21,171);
        ballX += vx;
        ballY += vy;
        if (ballX <= 9 || ballX >= 183) vx = -vx;
        if (ballY <= 18) vy = 2;
        if (vy > 0 && ballY >= 108) {
            if (std::abs(ballX-paddle) <= 19) {
                ++hits;
                vy = -2;
                vx = ballX < paddle ? -2 : 2;
            } else {
                hits = 0;
                ballX = 96;
                ballY = 44;
                vy = -2;
            }
        }
        pixels.fill(0xff291710);
        for (int y=22;y<106;y+=8)
            for (int x=12;x<183;x+=8) rect(x,y,1,1,0xff4b3023);
        rect(3,13,186,1,0xff9f6940);
        rect(3,13,1,109,0xff9f6940);
        rect(188,13,1,109,0xff9f6940);
        for (int i=0;i<20;++i) rect(7+i*9,5,7,3,i<hits%21 ? 0xff9bf939 : 0xff4b3023);
        rect(ballX-3,ballY-3,7,7,0xff4882fc);
        rect(ballX-2,ballY-2,5,4,0xffadfaff);
        rect(paddle-16,112,32,4,manual ? 0xff9bf939 : 0xffdcc03b);
        context->UpdateSubresource(target,0,nullptr,pixels.data(),width*sizeof(Color),0);
    }
};
