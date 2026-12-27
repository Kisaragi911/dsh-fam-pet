// Build tool only. AVAssetWriter preserves Apple's layered HEVC metadata.
// Input is a stream of BGRA frames decoded by libvpx, including BlockAdditional.
#import <AVFoundation/AVFoundation.h>

// libvpx supplies straight BGRA. HEVC with Alpha defaults to premultiplied
// color, so unscaled RGB in nearly transparent pixels creates bright specks.
static void premultiplyBGRA(uint8_t *row, int width) {
  for (int x = 0; x < width; x++, row += 4) {
    const int alpha = row[3];
    if (alpha == 255) continue;
    for (int c = 0; c < 3; c++) {
      row[c] = (row[c] * alpha + 127) / 255;
    }
  }
}

int main(int argc, char **argv) {
  @autoreleasepool {
    if (argc != 6) return 1;
    NSURL *dest = [NSURL fileURLWithPath:@(argv[1])];
    int w = atoi(argv[2]), h = atoi(argv[3]), fps = atoi(argv[4]), frames = atoi(argv[5]);
    NSError *error = nil;
    AVAssetWriter *writer = [[AVAssetWriter alloc] initWithURL:dest
      fileType:AVFileTypeQuickTimeMovie error:&error];
    if (!writer) { NSLog(@"%@", error); return 1; }
    NSDictionary *settings = @{
      AVVideoCodecKey: AVVideoCodecTypeHEVCWithAlpha,
      AVVideoWidthKey: @(w), AVVideoHeightKey: @(h),
      AVVideoCompressionPropertiesKey: @{
        AVVideoQualityKey: @0.7, AVVideoAllowFrameReorderingKey: @NO
      }
    };
    AVAssetWriterInput *input = [AVAssetWriterInput
      assetWriterInputWithMediaType:AVMediaTypeVideo outputSettings:settings];
    AVAssetWriterInputPixelBufferAdaptor *adaptor = [AVAssetWriterInputPixelBufferAdaptor
      assetWriterInputPixelBufferAdaptorWithAssetWriterInput:input
      sourcePixelBufferAttributes:@{
        (id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
        (id)kCVPixelBufferWidthKey: @(w), (id)kCVPixelBufferHeightKey: @(h)
      }];
    [writer addInput:input];
    if (![writer startWriting]) { NSLog(@"%@", writer.error); return 1; }
    [writer startSessionAtSourceTime:kCMTimeZero];
    for (int i = 0; i < frames; i++) {
      @autoreleasepool {
        CVPixelBufferRef buf;
        if (CVPixelBufferPoolCreatePixelBuffer(NULL, adaptor.pixelBufferPool, &buf)) return 2;
        if (CVPixelBufferLockBaseAddress(buf, 0)) return 2;
        // CoreVideo may pad individual rows.
        for (int y = 0; y < h; y++) {
          uint8_t *row = CVPixelBufferGetBaseAddress(buf) + y * CVPixelBufferGetBytesPerRow(buf);
          if (fread(row, 4, w, stdin) != w) return 3;
          premultiplyBGRA(row, w);
        }
        CVBufferSetAttachment(buf, kCVImageBufferAlphaChannelModeKey,
          kCVImageBufferAlphaChannelMode_PremultipliedAlpha, kCVAttachmentMode_ShouldPropagate);
        CVPixelBufferUnlockBaseAddress(buf, 0);
        while (!input.readyForMoreMediaData && writer.status == AVAssetWriterStatusWriting)
          usleep(1000);
        BOOL ok = [adaptor appendPixelBuffer:buf withPresentationTime:CMTimeMake(i, fps)];
        CVPixelBufferRelease(buf);
        if (!ok) { NSLog(@"%@", writer.error); return 4; }
      }
    }
    if (fgetc(stdin) != EOF) return 3;
    [writer endSessionAtSourceTime:CMTimeMake(frames, fps)];
    [input markAsFinished];
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [writer finishWritingWithCompletionHandler:^{ dispatch_semaphore_signal(done); }];
    dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
    if (writer.status != AVAssetWriterStatusCompleted) { NSLog(@"%@", writer.error); return 5; }
    return 0;
  }
}
