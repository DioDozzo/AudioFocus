// Two uses of a Core Audio tap on an app's sound:
// - volume: macOS mutes the original, we scale it and play it on the output device;
// - meter: we only listen (the app plays as usual), to notice when it plays exact zeros = muted, or that
//   real sound reaches us. Without the permission a tap gives only zeros and no error, and a volume tap
//   would leave the app silent: volume.rs starts one only after a meter heard something.
// Measured on 12 Dec: no work and no "keep awake" while the app is silent; 2 s to set up on
// Bluetooth headphones; a playing film never had one block of exact zeros, a muted one only those.
// Not measured: a truly silent scene, which may look muted too.
#import <CoreAudio/CoreAudio.h>
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <stdatomic.h>

typedef struct {
    AudioObjectID tap;
    AudioObjectID aggregate;
    AudioDeviceIOProcID proc;
    _Atomic float target; // set by AudioFocus
    float current;        // only the audio thread uses it: it glides to target
    int meter_only;
    double rate;          // frames per second of the tap
    _Atomic uint64_t zero_frames; // frames of exact zeros in a row, up to now
    _Atomic int heard;            // 1 once something other than zeros came through
} AFTap;

// Runs on the audio thread: no locks and no allocations here.
static OSStatus io_proc(__unused AudioObjectID device, __unused const AudioTimeStamp *now,
                        const AudioBufferList *in, __unused const AudioTimeStamp *in_time,
                        AudioBufferList *out, __unused const AudioTimeStamp *out_time, void *client) {
    AFTap *t = client;
    float from = t->current, target = from; // where this block ends: see below
    // The tap comes after the output device's own inputs (if any): it is the last input buffer
    const AudioBuffer *src = in && in->mNumberBuffers ? &in->mBuffers[in->mNumberBuffers - 1] : NULL;
    UInt32 in_channels = src && src->mData ? src->mNumberChannels : 0;
    UInt32 in_frames = in_channels ? src->mDataByteSize / (sizeof(float) * in_channels) : 0;

    int silent = 1;
    for (UInt32 k = 0; k < in_frames * in_channels && silent; k++)
        if (((const float *)src->mData)[k] != 0.0f) silent = 0;
    if (silent) {
        atomic_fetch_add_explicit(&t->zero_frames, in_frames, memory_order_relaxed);
    } else {
        atomic_store_explicit(&t->zero_frames, 0, memory_order_relaxed);
        atomic_store_explicit(&t->heard, 1, memory_order_relaxed);
    }
    if (t->meter_only) {
        for (UInt32 b = 0; b < out->mNumberBuffers; b++)
            if (out->mBuffers[b].mData) memset(out->mBuffers[b].mData, 0, out->mBuffers[b].mDataByteSize);
        return noErr;
    }

    // Towards the volume you set, two thirds of the way every 40 ms: a slider moves in steps, the ear
    // must not hear them
    float goal = atomic_load_explicit(&t->target, memory_order_relaxed);
    target = fabsf(goal - from) < 0.0005f ? goal : goal + (from - goal) * expf(-(float)in_frames / (float)(t->rate * 0.04));

    UInt32 channel = 0; // output channel number across buffers
    for (UInt32 b = 0; b < out->mNumberBuffers; b++) {
        AudioBuffer *dst = &out->mBuffers[b];
        float *o = dst->mData;
        UInt32 channels = dst->mNumberChannels;
        if (!o || !channels) continue;
        UInt32 frames = dst->mDataByteSize / (sizeof(float) * channels);
        for (UInt32 c = 0; c < channels; c++, channel++) {
            // Stereo to stereo; a mono tap goes to every channel; extra channels stay silent
            long from_channel = channel < in_channels ? (long)channel : (in_channels == 1 ? 0 : -1);
            for (UInt32 f = 0; f < frames; f++) {
                float v = 0;
                if (from_channel >= 0 && f < in_frames) {
                    float g = from + (target - from) * (float)f / (float)frames;
                    v = ((const float *)src->mData)[f * in_channels + from_channel] * g;
                }
                o[f * channels + c] = v;
            }
        }
    }
    t->current = target;
    return noErr;
}

static NSString *default_output_uid(void) {
    AudioObjectPropertyAddress a = {kAudioHardwarePropertyDefaultOutputDevice,
                                    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    AudioObjectID device = 0;
    UInt32 size = sizeof device;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &size, &device) || !device)
        return nil;
    a.mSelector = kAudioDevicePropertyDeviceUID;
    CFStringRef uid = NULL;
    size = sizeof uid;
    if (AudioObjectGetPropertyData(device, &a, 0, NULL, &size, &uid) || !uid) return nil;
    return (__bridge_transfer NSString *)uid;
}

void af_tap_stop(void *handle) {
    AFTap *t = handle;
    if (!t) return;
    if (t->proc) {
        AudioDeviceStop(t->aggregate, t->proc);
        AudioDeviceDestroyIOProcID(t->aggregate, t->proc);
    }
    if (t->aggregate) AudioHardwareDestroyAggregateDevice(t->aggregate);
    if (t->tap) AudioHardwareDestroyProcessTap(t->tap);
    free(t);
}

/// Start lowering the apps with these bundle IDs to `gain` (0...1), or only listening to them
/// (`meter_only`). NULL on failure, with *status: -1 = this macOS is too old (needs 26),
/// -2 = no output device, else the Core Audio error.
void *af_tap_start(const char *const *bundle_ids, int count, float gain, int meter_only, int *status) {
    @autoreleasepool {
        CATapDescription *d = [[CATapDescription alloc] init];
        if (![d respondsToSelector:@selector(setBundleIDs:)]) {
            *status = -1;
            return NULL;
        }
        NSMutableArray<NSString *> *ids = [NSMutableArray array];
        for (int i = 0; i < count; i++) [ids addObject:[NSString stringWithUTF8String:bundle_ids[i]]];
        d.bundleIDs = ids;
        d.processRestoreEnabled = YES; // the app quits and comes back: still lowered
        d.mixdown = YES;
        d.mono = NO;
        d.exclusive = NO;
        d.privateTap = YES;
        d.muteBehavior = meter_only ? CATapUnmuted : CATapMutedWhenTapped;
        d.name = meter_only ? @"AudioFocus meter" : @"AudioFocus volume";

        NSString *output = default_output_uid();
        if (!output) {
            *status = -2;
            return NULL;
        }
        AFTap *t = calloc(1, sizeof *t);
        atomic_store(&t->target, gain);
        t->current = gain;
        t->meter_only = meter_only;
        t->rate = 48000;
        OSStatus s = AudioHardwareCreateProcessTap(d, &t->tap);
        if (!s) {
            AudioObjectPropertyAddress a = {kAudioTapPropertyFormat, kAudioObjectPropertyScopeGlobal,
                                            kAudioObjectPropertyElementMain};
            AudioStreamBasicDescription format = {0};
            UInt32 size = sizeof format;
            if (!AudioObjectGetPropertyData(t->tap, &a, 0, NULL, &size, &format) && format.mSampleRate > 0)
                t->rate = format.mSampleRate;
        }
        if (!s) {
            NSDictionary *aggregate = @{
                @kAudioAggregateDeviceNameKey : @"AudioFocus volume",
                // devices.rs hides every device whose UID starts like this: it is ours, not one to choose
                @kAudioAggregateDeviceUIDKey : [@"com.audiofocus.tap." stringByAppendingString:[NSUUID UUID].UUIDString],
                @kAudioAggregateDeviceMainSubDeviceKey : output,
                @kAudioAggregateDeviceIsPrivateKey : @YES,
                @kAudioAggregateDeviceIsStackedKey : @NO,
                @kAudioAggregateDeviceTapAutoStartKey : @YES,
                @kAudioAggregateDeviceSubDeviceListKey : @[ @{@kAudioSubDeviceUIDKey : output} ],
                @kAudioAggregateDeviceTapListKey : @[ @{
                    @kAudioSubTapUIDKey : d.UUID.UUIDString,
                    @kAudioSubTapDriftCompensationKey : @YES,
                } ],
            };
            s = AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)aggregate, &t->aggregate);
        }
        if (!s) s = AudioDeviceCreateIOProcID(t->aggregate, io_proc, t, &t->proc);
        if (!s) s = AudioDeviceStart(t->aggregate, t->proc);
        if (s) {
            af_tap_stop(t);
            *status = (int)s;
            return NULL;
        }
        *status = 0;
        return t;
    }
}

/// Seconds of exact zeros in a row; *heard = 1 if real sound ever came through this tap.
double af_tap_silence(void *handle, int *heard) {
    AFTap *t = handle;
    *heard = atomic_load_explicit(&t->heard, memory_order_relaxed);
    return (double)atomic_load_explicit(&t->zero_frames, memory_order_relaxed) / t->rate;
}

void af_tap_set_gain(void *handle, float gain) {
    AFTap *t = handle;
    if (t) atomic_store(&t->target, gain);
}
