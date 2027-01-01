#import <Foundation/Foundation.h>
#import <Vision/Vision.h>

// Return at most two centers. A second match already rules out a safe click.
// Vision uses a bottom-left origin. The caller expects top-left fractions.
int kame_find_text(const unsigned char *bytes, size_t length, const char *target, double *centers) {
    @autoreleasepool {
        NSOperatingSystemVersion minVersion = {13, 0, 0};
        if ([[NSProcessInfo processInfo] isOperatingSystemAtLeastVersion:minVersion]) {
            NSString *label = [NSString stringWithUTF8String:target];
            NSData *image = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
            VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithData:image options:@{}];
            VNRecognizeTextRequest *request = [[VNRecognizeTextRequest alloc] init];
            request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
            request.recognitionLanguages = @[@"ko-KR", @"en-US"];
            request.usesLanguageCorrection = NO;
            if (![handler performRequests:@[request] error:nil]) return -1;
            int count = 0;
            for (VNRecognizedTextObservation *line in request.results) {
                VNRecognizedText *text = [line topCandidates:1].firstObject;
                NSString *value = [text.string stringByTrimmingCharactersInSet:
                    NSCharacterSet.whitespaceAndNewlineCharacterSet];
                if (!text || [value caseInsensitiveCompare:label] != NSOrderedSame) continue;
                if (text.confidence < 0.7) return -2;
                centers[count * 2] = CGRectGetMidX(line.boundingBox);
                centers[count * 2 + 1] = 1.0 - CGRectGetMidY(line.boundingBox);
                if (++count == 2) break;
            }
            return count;
        }
        return -1;
    }
}
