// Read lifetime SSD figures straight from the drive through IOKit's SMART
// plug-ins, so no third-party tool (smartmontools) is needed.
//
// NVMe (Apple silicon and T2 Macs): IONVMeSMARTInterface, log page 02h.
// SATA (e.g. a Samsung 860 EVO in a 2019 iMac): IOATASMARTInterface,
// attribute table.
//
// The SMART pages are parsed by byte offset (NVMe spec / ATA attribute
// layout) rather than through header struct field names.

#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <IOKit/IOCFPlugIn.h>
#include <IOKit/storage/nvme/NVMeSMARTLibExternal.h>
#include <IOKit/storage/ata/ATASMARTLib.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    int kind;                 // 1 = NVMe, 2 = SATA
    uint64_t bytes_written;
    uint64_t bytes_read;
    int percent_used;         // -1 when unknown
    int64_t power_on_hours;   // -1 when unknown
} mc_ssd_info;

static uint64_t le64(const uint8_t *p) {
    uint64_t v = 0;
    for (int i = 7; i >= 0; i--) v = (v << 8) | p[i];
    return v;
}

static int read_nvme(mc_ssd_info *out) {
    io_iterator_t it = 0;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IONVMeController"), &it) != KERN_SUCCESS)
        return -1;
    int rc = -1;
    io_object_t svc;
    while (rc != 0 && (svc = IOIteratorNext(it))) {
        IOCFPlugInInterface **plug = NULL;
        SInt32 score = 0;
        if (IOCreatePlugInInterfaceForService(svc, kIONVMeSMARTUserClientTypeID, kIOCFPlugInInterfaceID, &plug, &score) == kIOReturnSuccess && plug) {
            IONVMeSMARTInterface **smart = NULL;
            if ((*plug)->QueryInterface(plug, CFUUIDGetUUIDBytes(kIONVMeSMARTInterfaceID), (LPVOID *)&smart) == S_OK && smart) {
                uint8_t page[512];
                memset(page, 0, sizeof page);
                if ((*smart)->SMARTReadData(smart, (struct nvme_smart_log *)page) == kIOReturnSuccess) {
                    // Data units are thousands of 512-byte sectors.
                    out->kind = 1;
                    out->percent_used = page[5];
                    out->bytes_read = le64(page + 32) * 512000ULL;
                    out->bytes_written = le64(page + 48) * 512000ULL;
                    out->power_on_hours = (int64_t)le64(page + 128);
                    rc = out->bytes_written > 0 ? 0 : -1;
                }
                (*smart)->Release(smart);
            }
            IODestroyPlugInInterface(plug);
        }
        IOObjectRelease(svc);
    }
    IOObjectRelease(it);
    return rc;
}

static int read_ata(mc_ssd_info *out) {
    io_iterator_t it = 0;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOBlockStorageDevice"), &it) != KERN_SUCCESS)
        return -1;
    int rc = -1;
    io_object_t svc;
    while (rc != 0 && (svc = IOIteratorNext(it))) {
        CFTypeRef capable = IORegistryEntryCreateCFProperty(svc, CFSTR("SMART Capable"), kCFAllocatorDefault, 0);
        int ok = capable && CFGetTypeID(capable) == CFBooleanGetTypeID() && CFBooleanGetValue((CFBooleanRef)capable);
        if (capable) CFRelease(capable);
        IOCFPlugInInterface **plug = NULL;
        SInt32 score = 0;
        if (ok && IOCreatePlugInInterfaceForService(svc, kIOATASMARTUserClientTypeID, kIOCFPlugInInterfaceID, &plug, &score) == kIOReturnSuccess && plug) {
            IOATASMARTInterface **smart = NULL;
            if ((*plug)->QueryInterface(plug, CFUUIDGetUUIDBytes(kIOATASMARTInterfaceID), (LPVOID *)&smart) == S_OK && smart) {
                uint8_t data[512];
                memset(data, 0, sizeof data);
                if ((*smart)->SMARTReadData(smart, (ATASMARTData *)data) == kIOReturnSuccess) {
                    // 30 attributes of 12 bytes from offset 2:
                    // id, flags(2), current, worst, raw(6), reserved.
                    uint64_t written = 0, read = 0;
                    int used = -1;
                    int64_t hours = -1;
                    for (int i = 0; i < 30; i++) {
                        const uint8_t *a = data + 2 + i * 12;
                        uint64_t raw = 0;
                        for (int b = 5; b >= 0; b--) raw = (raw << 8) | a[5 + b];
                        switch (a[0]) {
                            case 9: hours = (int64_t)(raw & 0xffffffffULL); break;
                            case 177: used = 100 - a[3]; break;   // Samsung wear levelling (normalised)
                            case 231: if (used < 0) used = 100 - a[3]; break; // SSD life left
                            case 241: written = raw * 512ULL; break;  // Total LBAs written
                            case 242: read = raw * 512ULL; break;
                        }
                    }
                    if (written > 0) {
                        out->kind = 2;
                        out->bytes_written = written;
                        out->bytes_read = read;
                        out->percent_used = used < 0 ? -1 : used;
                        out->power_on_hours = hours;
                        rc = 0;
                    }
                }
                (*smart)->Release(smart);
            }
            IODestroyPlugInInterface(plug);
        }
        IOObjectRelease(svc);
    }
    IOObjectRelease(it);
    return rc;
}

int mc_read_ssd(mc_ssd_info *out) {
    memset(out, 0, sizeof *out);
    out->percent_used = -1;
    out->power_on_hours = -1;
    if (read_nvme(out) == 0) return 0;
    memset(out, 0, sizeof *out);
    out->percent_used = -1;
    out->power_on_hours = -1;
    return read_ata(out);
}
