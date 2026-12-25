//! Runs the frames `cases.py` writes through the Rust frame producer and prints one answer per line.
//! `run.sh` adds this to a copy of the crate as a child of `sand`, which can reach every private item.
//! `../script.blood` does the same with the Blood port.
use super::*;
use crate::{
    ChromaLocation, ColorMatrix, ColorPrimaries, ColorRange, ColorTransfer, DmaBufLayer, DmaBufObject,
    StreamFormat, VulkanImage,
};
use std::io::Read;
use std::str::SplitAsciiWhitespace;

struct Words<'a>(SplitAsciiWhitespace<'a>);

impl Words<'_> {
    fn u64(&mut self) -> u64 {
        self.0.next().unwrap().parse().unwrap()
    }
    fn u32(&mut self) -> u32 {
        self.u64() as u32
    }
    fn usize(&mut self) -> usize {
        self.u64() as usize
    }
    fn flag(&mut self) -> bool {
        self.u64() != 0
    }
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.u64()).map(|_| item(self)).collect()
    }

    fn format(&mut self) -> StreamFormat {
        use PixelFormat::*;
        StreamFormat {
            pixel_format: [Nv12, P010, Nv24, P410, I420, Bgra8, Rgba8][self.usize()],
            width: self.u32(),
            height: self.u32(),
            color_range: [ColorRange::Limited, ColorRange::Full][self.usize()],
            color_matrix: [ColorMatrix::Bt601, ColorMatrix::Bt709, ColorMatrix::Bt2020][self.usize()],
            color_transfer: [ColorTransfer::Sdr, ColorTransfer::Pq, ColorTransfer::Hlg][self.usize()],
            color_primaries: [ColorPrimaries::Bt709, ColorPrimaries::Bt2020][self.usize()],
            chroma_location: [ChromaLocation::Left, ChromaLocation::Center, ChromaLocation::TopLeft][self.usize()],
        }
    }

    fn dmabuf(&mut self) -> DmaBufFrame {
        let objects = self.list(|w| DmaBufObject {
            fd: w.u32() as i32,
            size: w.usize(),
            format_modifier: w.u64(),
        });
        let layers = self.list(|w| DmaBufLayer {
            format: w.u32(),
            planes: w.list(|w| DmaBufPlane {
                object_index: w.usize(),
                offset: w.usize(),
                pitch: w.usize(),
            }),
        });
        DmaBufFrame::new(objects, layers, Arc::new(()))
    }
}

fn noise(seed: &mut u32, count: usize) -> Vec<u8> {
    (0..count)
        .map(|_| {
            *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (*seed >> 16) as u8
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decoded(format: StreamFormat) -> DecodedVideoFrame {
    DecodedVideoFrame {
        format,
        planes: Vec::new(),
        dmabuf: None,
        vulkan: None,
        timestamp_us: 7,
    }
}

struct Bench {
    instance: ash::Instance,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    render: VulkanRenderDevice,
    command: vk::CommandBuffer,
    semaphore: vk::Semaphore,
}

impl Bench {
    unsafe fn open() -> Self {
        unsafe {
            let entry = ash::Entry::load().unwrap();
            let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
            let instance = entry
                .create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None)
                .unwrap();
            let physical = instance.enumerate_physical_devices().unwrap()[0];
            let family = instance
                .get_physical_device_queue_family_properties(physical)
                .iter()
                .position(|family| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
                .unwrap() as u32;
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&[1.0])];
            let mut timeline = vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true);
            let device = instance
                .create_device(
                    physical,
                    &vk::DeviceCreateInfo::default().queue_create_infos(&queues).push_next(&mut timeline),
                    None,
                )
                .unwrap();
            let pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default()
                        .queue_family_index(family)
                        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .unwrap();
            let command = device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1),
                )
                .unwrap()[0];
            let mut kind = vk::SemaphoreTypeCreateInfo::default()
                .semaphore_type(vk::SemaphoreType::TIMELINE)
                .initial_value(1);
            let semaphore = device
                .create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut kind), None)
                .unwrap();
            let render = VulkanRenderDevice {
                instance: instance.handle().as_raw() as usize,
                physical_device: physical.as_raw() as usize,
                device: device.handle().as_raw() as usize,
                queue: device.get_device_queue(family, 0).as_raw() as usize,
                queue_family: family,
                dmabuf_import_enabled: false,
                dmabuf_buffer_import_enabled: false,
            };
            std::mem::forget(entry);
            Self { instance, physical, device, render, command, semaphore }
        }
    }

    unsafe fn begin(&self) {
        unsafe {
            self.device
                .reset_command_buffer(self.command, vk::CommandBufferResetFlags::empty())
                .unwrap();
            self.device
                .begin_command_buffer(self.command, &vk::CommandBufferBeginInfo::default())
                .unwrap();
        }
    }

    unsafe fn finish(&self) {
        unsafe {
            self.device.end_command_buffer(self.command).unwrap();
            let queue = vk::Queue::from_raw(self.render.queue as u64);
            let commands = [self.command];
            self.device
                .queue_submit(queue, &[vk::SubmitInfo::default().command_buffers(&commands)], vk::Fence::null())
                .unwrap();
            self.device.queue_wait_idle(queue).unwrap();
        }
    }

    unsafe fn buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> ImportedBuffer {
        unsafe {
            let buffer = self
                .device
                .create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None)
                .unwrap();
            let needs = self.device.get_buffer_memory_requirements(buffer);
            let memory_type = find_memory_type(
                &self.instance,
                self.physical,
                needs.memory_type_bits,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )
            .unwrap();
            let memory = self
                .device
                .allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(needs.size)
                        .memory_type_index(memory_type),
                    None,
                )
                .unwrap();
            self.device.bind_buffer_memory(buffer, memory, 0).unwrap();
            ImportedBuffer { buffer, memory, device: self.device.clone() }
        }
    }

    unsafe fn filled(&self, bytes: &[u8]) -> ImportedBuffer {
        unsafe {
            let made = self.buffer(bytes.len() as u64, vk::BufferUsageFlags::TRANSFER_SRC);
            let mapped = self
                .device
                .map_memory(made.memory, 0, bytes.len() as u64, vk::MemoryMapFlags::empty())
                .unwrap();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast(), bytes.len());
            self.device.unmap_memory(made.memory);
            made
        }
    }

    unsafe fn barrier(&self, image: vk::Image, from: vk::ImageLayout, to: vk::ImageLayout) {
        let any = vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE;
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(from)
            .new_layout(to)
            .src_access_mask(if from == vk::ImageLayout::UNDEFINED { vk::AccessFlags::empty() } else { any })
            .dst_access_mask(any)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(image_color_range());
        unsafe {
            self.device.cmd_pipeline_barrier(
                self.command,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }

    /// Gives the slot an output like the producer's own that can also be read back.
    unsafe fn readable_slot(&self, producer: &mut LinuxFrameProducer, slot: usize, format: StreamFormat) {
        let Ok(texture_format) = GpuTextureFormat::for_stream_format(format) else { return };
        let (width, height) = (format.width, format.height);
        if producer.slots[slot].as_ref().is_some_and(|s| s.reusable(width, height, texture_format)) {
            return;
        }
        if let Some(old) = producer.slots[slot].take() {
            producer.destroy_slot(old);
        }
        producer.ensure_renderer(texture_format).unwrap();
        let output = create_gpu_image(
            &self.instance,
            self.physical,
            &self.device,
            width,
            height,
            texture_format.vulkan_format(),
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC,
        )
        .unwrap();
        let framebuffer = unsafe {
            self.device
                .create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(producer.renderers[&texture_format].render_pass)
                        .attachments(&[output.view])
                        .width(width)
                        .height(height)
                        .layers(1),
                    None,
                )
                .unwrap()
        };
        producer.slots[slot] = Some(FrameSlotResources {
            width,
            height,
            texture_format,
            output,
            output_initialized: false,
            framebuffer,
            cpu: None,
            sand: None,
            owned_input_views: Vec::new(),
            frame: None,
        });
    }

    /// Records a copy of the slot's output, submits everything recorded and returns the pixels.
    unsafe fn read_slot(&self, producer: &LinuxFrameProducer, slot: usize) -> Vec<u8> {
        let shown = producer.slots[slot].as_ref().unwrap();
        let pixel = if shown.texture_format == GpuTextureFormat::Rgba16Float { 8 } else { 4 };
        let size = shown.width as usize * shown.height as usize * pixel;
        unsafe {
            let readback = self.buffer(size as u64, vk::BufferUsageFlags::TRANSFER_DST);
            let sampled = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
            self.barrier(shown.output.image, sampled, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
            self.device.cmd_copy_image_to_buffer(
                self.command,
                shown.output.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                readback.buffer,
                &[plane_copy(0, vk::ImageAspectFlags::COLOR, shown.width, shown.height)],
            );
            self.barrier(shown.output.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, sampled);
            self.finish();
            let mapped = self
                .device
                .map_memory(readback.memory, 0, size as u64, vk::MemoryMapFlags::empty())
                .unwrap();
            let bytes = std::slice::from_raw_parts(mapped.cast::<u8>(), size).to_vec();
            self.device.unmap_memory(readback.memory);
            bytes
        }
    }

    unsafe fn convert(&self, producer: &mut LinuxFrameProducer, slot: u32, frame: DecodedVideoFrame) -> String {
        unsafe {
            if (slot as usize) < producer.slots.len() {
                self.readable_slot(producer, slot as usize, frame.format);
            }
            self.begin();
            match producer.record_frame(frame, self.command.as_raw() as usize, slot) {
                Ok(done) => {
                    let pixels = self.read_slot(producer, slot as usize);
                    format!(
                        "ok {:?} {:?} {}x{} slot={} generation={} at={} {}",
                        done.color_space, done.texture_format, done.width, done.height, done.slot, done.generation,
                        done.timestamp_us, hex(&pixels)
                    )
                }
                Err(error) => {
                    self.finish();
                    format!("err {error}")
                }
            }
        }
    }

    /// An image filled from `upload` and left in `layout`, or `None` when the driver has no such format.
    unsafe fn stored(
        &self, format: vk::Format, flags: vk::ImageCreateFlags, size: (u32, u32), layout: vk::ImageLayout, upload: &ImportedBuffer,
        copies: &[vk::BufferImageCopy],
    ) -> Option<(vk::Image, vk::DeviceMemory)> {
        let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        unsafe {
            let _ = self.instance
                .get_physical_device_image_format_properties(
                    self.physical, format, vk::ImageType::TYPE_2D, vk::ImageTiling::OPTIMAL, usage, flags,
                )
                .ok()?;
            let image = self
                .device
                .create_image(
                    &vk::ImageCreateInfo::default()
                        .flags(flags)
                        .image_type(vk::ImageType::TYPE_2D)
                        .format(format)
                        .extent(vk::Extent3D { width: size.0, height: size.1, depth: 1 })
                        .mip_levels(1)
                        .array_layers(1)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .usage(usage),
                    None,
                )
                .unwrap();
            let needs = self.device.get_image_memory_requirements(image);
            let memory_type = find_memory_type(
                &self.instance, self.physical, needs.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .unwrap();
            let memory = self
                .device
                .allocate_memory(
                    &vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(memory_type),
                    None,
                )
                .unwrap();
            self.device.bind_image_memory(image, memory, 0).unwrap();
            self.begin();
            self.barrier(image, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            self.device.cmd_copy_buffer_to_image(
                self.command, upload.buffer, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, copies,
            );
            self.barrier(image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, layout);
            self.finish();
            Some((image, memory))
        }
    }

    unsafe fn direct(&self, producer: &mut LinuxFrameProducer, w: &mut Words) -> String {
        let slot = w.u32();
        let format = w.format();
        let mut seed = w.u32();
        let storage = w.u64();
        let layout = vk::ImageLayout::from_raw(w.u32() as i32);
        let (width, height) = (format.width, format.height);
        let ten = format.pixel_format.is_ten_bit();
        let divisor = if format.pixel_format.is_444() { 1 } else { 2 };
        let (chroma_width, chroma_height) = (width / divisor, height / divisor);
        let sample = if ten { 2 } else { 1 };
        let luma_bytes = width as usize * height as usize * sample;
        let chroma_at = luma_bytes.next_multiple_of(4);
        let chroma_bytes = chroma_width as usize * chroma_height as usize * 2 * sample;
        let mut made = Vec::new();
        unsafe {
            let upload = self.filled(&noise(&mut seed, chroma_at + chroma_bytes));
            let chroma_at = chroma_at as u64;
            if storage == 2 {
                let packed = match format.pixel_format {
                    PixelFormat::Nv12 => vk::Format::G8_B8R8_2PLANE_420_UNORM,
                    PixelFormat::P010 => vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
                    PixelFormat::Nv24 => vk::Format::G8_B8R8_2PLANE_444_UNORM,
                    _ => vk::Format::G10X6_B10X6R10X6_2PLANE_444_UNORM_3PACK16,
                };
                made.push(self.stored(packed, vk::ImageCreateFlags::MUTABLE_FORMAT, (width, height), layout, &upload, &[
                    plane_copy(0, vk::ImageAspectFlags::PLANE_0, width, height),
                    plane_copy(chroma_at, vk::ImageAspectFlags::PLANE_1, chroma_width, chroma_height),
                ]));
            } else {
                let formats = match (ten, storage) {
                    (false, _) => [vk::Format::R8_UNORM, vk::Format::R8G8_UNORM],
                    (true, 0) => [vk::Format::R16_UNORM, vk::Format::R16G16_UNORM],
                    (true, _) => [vk::Format::R10X6_UNORM_PACK16, vk::Format::R10X6G10X6_UNORM_2PACK16],
                };
                let none = vk::ImageCreateFlags::empty();
                let color = vk::ImageAspectFlags::COLOR;
                made.push(self.stored(formats[0], none, (width, height), layout, &upload, &[plane_copy(0, color, width, height)]));
                made.push(self.stored(formats[1], none, (chroma_width, chroma_height), layout, &upload, &[
                    plane_copy(chroma_at, color, chroma_width, chroma_height),
                ]));
            }
            let answer = if made.iter().any(Option::is_none) {
                "unsupported storage".to_owned()
            } else {
                let (usage, flags) = (w.u32(), w.u32());
                let families = w.list(|w| w.u32());
                let foreign = w.flag();
                let images = w.list(|w| VulkanImage {
                    image: match w.usize() {
                        0 => 0,
                        source => made[source - 1].unwrap().0.as_raw(),
                    },
                    width: w.u32(),
                    height: w.u32(),
                    format: w.u32() as i32,
                    layout: w.u32() as i32,
                    access: 0,
                    semaphore: if w.flag() { self.semaphore.as_raw() } else { 0 },
                    semaphore_value: w.u64(),
                    queue_family: w.u32(),
                });
                let frame = VulkanVideoFrame::new(
                    self.render.instance,
                    self.render.physical_device,
                    self.render.device + usize::from(foreign),
                    families,
                    usage,
                    flags,
                    images,
                    0,
                    None,
                    None,
                    Arc::new(()),
                );
                self.convert(producer, slot, DecodedVideoFrame { vulkan: Some(Arc::new(frame)), ..decoded(format) })
            };
            if let Some(shown) = producer.slots.get_mut(slot as usize).and_then(Option::as_mut) {
                shown.frame = None;
            }
            for (image, memory) in made.into_iter().flatten() {
                self.device.destroy_image(image, None);
                self.device.free_memory(memory, None);
            }
            answer
        }
    }

    unsafe fn sand(&self, producer: &mut LinuxFrameProducer, w: &mut Words) -> String {
        let format = w.format();
        let mut seed = w.u32();
        let metadata = w.dmabuf();
        let layout = match SandLayout::new(&metadata, format) {
            Ok(layout) => layout,
            Err(error) => return format!("err {error}"),
        };
        let mut plan = format!("sizes={:?}", layout.buffer_sizes);
        for plane in &layout.planes {
            plan += &format!(" object={}", plane.object);
            for r in &plane.regions {
                plan += &format!(
                    " {}/{}/{}/{}/{}x{}", r.buffer_offset, r.buffer_row_length, r.buffer_image_height, r.image_offset.x,
                    r.image_extent.width, r.image_extent.height
                );
            }
        }
        unsafe {
            let buffers = metadata.objects.iter().map(|object| self.filled(&noise(&mut seed, object.size))).collect();
            self.readable_slot(producer, 0, format);
            let shown = producer.slots[0].as_mut().unwrap();
            shown.frame = None;
            let mut images = shown.sand.take().unwrap_or_else(|| {
                SandImages::new(&self.instance, self.physical, &self.device, format.width, format.height).unwrap()
            });
            let source = Arc::new(DecodedVideoFrame { dmabuf: Some(Arc::new(metadata)), ..decoded(format) });
            let frame = ImportedSandFrame { buffers, layout, source };
            self.begin();
            images.record_pixels(&self.device, self.command, &frame);
            let (luma, chroma) = images.views();
            producer.slots[0].as_mut().unwrap().sand = Some(images);
            producer.update_descriptors(0, luma, chroma);
            let prepared = PreparedLinuxFrame::Sand(frame);
            producer
                .record_conversion(
                    0, self.command, &prepared, format.width, format.height, format.color_matrix,
                    format.color_range == ColorRange::Full, format.chroma_location,
                )
                .unwrap();
            producer.slots[0].as_mut().unwrap().frame = Some(prepared);
            format!("ok {plan} {}", hex(&self.read_slot(producer, 0)))
        }
    }
}

fn plane_copy(offset: u64, aspect: vk::ImageAspectFlags, width: u32, height: u32) -> vk::BufferImageCopy {
    vk::BufferImageCopy::default()
        .buffer_offset(offset)
        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(aspect).layer_count(1))
        .image_extent(vk::Extent3D { width, height, depth: 1 })
}

fn cpu(w: &mut Words) -> (u32, DecodedVideoFrame) {
    let slot = w.u32();
    let format = w.format();
    let mut seed = w.u32();
    let planes = w.list(|w| FramePlane {
        stride: w.usize(),
        rows: w.usize(),
        data: noise(&mut seed, w.usize()).into(),
    });
    (slot, DecodedVideoFrame { planes, ..decoded(format) })
}

fn route(render: VulkanRenderDevice, w: &mut Words) -> String {
    let render = VulkanRenderDevice { dmabuf_import_enabled: w.flag(), dmabuf_buffer_import_enabled: w.flag(), ..render };
    let format = w.format();
    let metadata = w.dmabuf();
    let planes = match yuv_dmabuf_layout(&metadata, format.pixel_format) {
        Ok((object, luma, chroma)) => format!(
            "{object} {} {} {} {} coded={}", luma.offset, luma.pitch, chroma.offset, chroma.pitch,
            crate::format::nv12_coded_height(&luma, &chroma, format.height)
        ),
        Err(error) => error.to_string(),
    };
    let frame = DecodedVideoFrame { dmabuf: Some(Arc::new(metadata)), ..decoded(format) };
    let valid = frame.validate().map_or_else(|error| error.to_string(), |()| "valid".to_owned());
    let route = dmabuf_import_route(&frame, render).map_or_else(|error| error.to_string(), |route| format!("{route:?}"));
    format!("{valid}; {route}; {planes}")
}

pub fn run() {
    let mut script = String::new();
    std::io::stdin().read_to_string(&mut script).unwrap();
    unsafe {
        let bench = Bench::open();
        let mut producer = LinuxFrameProducer::new_with_slots(bench.render, 2).unwrap();
        for line in script.lines() {
            let mut w = Words(line.split_ascii_whitespace());
            println!("{}", match w.0.next().unwrap() {
                "cpu" => {
                    let (slot, frame) = cpu(&mut w);
                    bench.convert(&mut producer, slot, frame)
                }
                "direct" => bench.direct(&mut producer, &mut w),
                "sand" => bench.sand(&mut producer, &mut w),
                "route" => route(bench.render, &mut w),
                other => panic!("unknown case {other}"),
            });
        }
    }
}
