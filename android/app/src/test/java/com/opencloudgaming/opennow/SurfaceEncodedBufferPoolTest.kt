package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test
import java.nio.ByteBuffer

class SurfaceEncodedBufferPoolTest {
    @Test fun deferredInputOwnsItsBytesAfterBorrowedNativeStorageChanges() {
        val bytes = byteArrayOf(0, 0, 0, 1, 0x67, 2, 3)
        val original = ByteBuffer.wrap(bytes)
        val copied = SurfaceEncodedBufferPool().copy(original)
        bytes.fill(0)
        assertEquals(0x67, copied.get(4).toInt())
        assertEquals(0, original.position())
    }

    @Test fun copiesOnlyRemainingRangeWithoutChangingSourcePosition() {
        val original = ByteBuffer.wrap(byteArrayOf(9, 1, 2, 3, 9)).apply { position(1); limit(4) }
        val copied = SurfaceEncodedBufferPool().copy(original)
        assertEquals(3, copied.remaining())
        assertEquals(1, copied.get().toInt())
        assertEquals(1, original.position())
        assertEquals(4, original.limit())
    }

    @Test fun reusedBufferHasNoStaleBytesInItsVisibleRange() {
        val pool = SurfaceEncodedBufferPool()
        val first = pool.copy(ByteBuffer.wrap(byteArrayOf(1, 2, 3, 4)))
        pool.recycle(first)
        val second = pool.copy(ByteBuffer.wrap(byteArrayOf(5, 6)))
        assertSame(first, second)
        assertEquals(2, second.remaining())
        assertEquals(5, second.get().toInt())
        assertEquals(6, second.get().toInt())
    }

    @Test fun codecInputReadsHeapSlicesAndBorrowedDirectBuffersWithoutMovingThem() {
        val bytes = byteArrayOf(9, 8, 7, 1, 2, 3, 6)
        val heap = ByteBuffer.wrap(bytes, 2, 5).slice()
        val direct = ByteBuffer.allocateDirect(5).apply { put(bytes, 2, 5); flip() }
        val input = ByteBuffer.allocateDirect(32)
        for (source in listOf(heap, heap.asReadOnlyBuffer(), direct, direct.asReadOnlyBuffer())) {
            source.position(1).mark().limit(4)
            input.position(2).limit(2)
            input.copySurfaceInput(source)
            assertEquals(1, source.position())
            assertEquals(4, source.limit())
            source.reset()
            assertEquals(0, input.position())
            assertEquals(3, input.remaining())
            assertArrayEquals(byteArrayOf(1, 2, 3), ByteArray(3).also { input.get(it) })
        }
    }

    @Test fun smallDeltaFramesLeaveTheLargeBufferForTheNextKeyFrame() {
        val pool = SurfaceEncodedBufferPool()
        val large = ByteBuffer.allocate(100)
        val small = ByteBuffer.allocate(10)
        pool.recycle(large)
        pool.recycle(small)
        assertSame(small, pool.copy(ByteBuffer.allocate(9)))
        assertSame(large, pool.copy(ByteBuffer.allocate(99)))
    }

    @Test fun saturatedPoolAdaptsToLargerFramesWithinItsSlotAndByteLimits() {
        val pool = SurfaceEncodedBufferPool()
        val small = List(8) { ByteBuffer.allocate(8) }
        small.forEach(pool::recycle)
        val larger = ByteBuffer.allocate(100)
        pool.recycle(larger)
        val oversizedForRemainingBudget = ByteBuffer.allocate(4 * 1024 * 1024)
        pool.recycle(oversizedForRemainingBudget)
        assertSame(larger, pool.copy(ByteBuffer.allocate(99)))
        repeat(7) {
            val next = pool.copy(ByteBuffer.allocate(8))
            assertTrue(small.any { it === next })
        }
        val next = pool.copy(ByteBuffer.allocate(8))
        assertFalse(small.any { it === next })
        assertNotSame(oversizedForRemainingBudget, next)
    }

    @Test fun oversizedBuffersAreNotRetainedByThePool() {
        val pool = SurfaceEncodedBufferPool()
        val large = ByteBuffer.allocate(4 * 1024 * 1024 + 1)
        pool.recycle(large)
        assertNotSame(large, pool.copy(ByteBuffer.wrap(byteArrayOf(1))))
    }
}
